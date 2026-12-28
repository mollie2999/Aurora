//! What the title row, the tabs and the bottom bar open: the five top menus,
//! the lists under the tabs, the account menu and "Add a Game". `shell.rs`
//! opens and closes them; here is what they hold.

use super::login as login_window;
use super::system_info;
use crate::app::SteamApp;
use crate::builtin::community_home;
use crate::login;
use client::{Command, Link};
use egui::{Align, Color32, Ui};
use extensions::{Action, Env};
use i18n::t;
use crate::parental::{self, Then};
use model::parental::Feature;
use model::{Persona, PersonaState, SteamId};
use ui::Theme;
use ui::steam_style as s;
use ui::widgets as w;

/// What this view remembers between frames.
#[derive(Default)]
pub struct State {}

/// An entry of a menu. True when it was picked, which also closes the menu.
fn item(ui: &mut Ui, label: &str) -> bool {
    item_of(ui, None, None, label)
}

/// An entry that needs a part of Steam, which Family View may have closed.
fn item_of(ui: &mut Ui, part: Option<Feature>, then: Option<Then>, label: &str) -> bool {
    let picked = parental::menu_item(ui, part, then, |ui| s::menu_item(ui, label));
    if picked {
        ui.close();
    }
    picked
}

/// An entry that opens a page.
fn page(ui: &mut Ui, actions: &mut Vec<Action>, label: &str, page: &str, arg: Option<&str>) {
    let action = Action::Navigate { page: page.into(), arg: arg.map(String::from) };
    if item_of(ui, parental::part_of_page(ui.ctx(), page, arg), Some(Then::Go(action.clone())), label) {
        actions.push(action);
    }
}

/// An entry that opens a page of the web.
fn web(ui: &mut Ui, label: &str, url: &str) {
    if item_of(ui, parental::part_of_url(ui.ctx(), url), Some(Then::Url(url.into())), label) {
        crate::links::open_http(url);
    }
}

/// A title of the title row whose menu Family View has closed.
pub fn closed_title(app: &mut SteamApp, ui: &mut Ui, title: &str, height: f32) {
    if dim_title(ui, title, height).clicked() {
        parental::may(app, Some(Feature::Friends), None);
    }
}

fn dim_title(ui: &mut Ui, title: &str, height: f32) -> egui::Response {
    let word = ui.painter().layout_no_wrap(title.to_owned(), w::font(12.0), Color32::PLACEHOLDER);
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(word.size().x + 8.0, height), egui::Sense::click());
    s::galley(ui.painter(), egui::pos2(rect.left() + 4.0, rect.center().y + 0.5), Align::Min, word, super::shell::DIM);
    s::focus(ui, &resp, rect.shrink2(egui::vec2(0.0, 6.0)), 2.0);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, title));
    resp
}

/// The two entries that end the session, each after a question.
fn leave(ui: &mut Ui, sign_out: &str) {
    if item(ui, t!("Change Account…")) {
        ask_to_leave(ui.ctx(), true);
    }
    if item(ui, sign_out) {
        ask_to_leave(ui.ctx(), false);
    }
}

/// The question that is open before the session ends.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Leaving {
    SignOut { forget: bool },
    Change,
}

fn leaving_id() -> egui::Id {
    egui::Id::unique("steam-leaving")
}

/// Opens the question before "Sign Out", or the list of accounts for "Change
/// Account", in the window that asks. It is kept in egui's memory, so every
/// page can call this.
pub fn ask_to_leave(ctx: &egui::Context, change: bool) {
    let question = if change { Leaving::Change } else { Leaving::SignOut { forget: true } };
    let window = ctx.viewport_id();
    ctx.data_mut(|d| d.insert_temp(leaving_id(), (window, question)));
}

/// Takes the question of [`ask_to_leave`] back. Once its session is over it
/// would come up again for the next account, and sign that one out.
pub fn stay(ctx: &egui::Context) {
    ctx.data_mut(|d| d.remove::<(egui::ViewportId, Leaving)>(leaving_id()));
}

/// The open question of [`ask_to_leave`], over the window that asked.
pub fn leaving(app: &mut SteamApp, ctx: &egui::Context) {
    let Some((window, mut question)) = ctx.data(|d| d.get_temp::<(egui::ViewportId, Leaving)>(leaving_id())) else { return };
    if window != ctx.viewport_id() {
        // The settings asked and are closed now: nobody waits for the answer.
        if window == super::settings_window::window_id() && !app.steam.settings.open {
            stay(ctx);
        }
        return;
    }
    let others: Vec<_> = app.saved.iter().filter(|a| a.account_name != app.state.account).cloned().collect();
    let open = match &mut question {
        // Nobody to choose: Steam goes to the form at once.
        Leaving::Change if others.is_empty() => {
            app.client.send(Command::LogOut);
            login::add_account(app);
            false
        }
        Leaving::Change => change_account(app, ctx, &others),
        Leaving::SignOut { forget } => {
            let modal = w::modal(ctx, egui::Id::unique("steam-sign-out")).show(ctx, |ui| sign_out_question(ui, forget));
            match modal.inner {
                Some(true) => {
                    if *forget {
                        app.client.send(Command::ForgetAccount { account: app.state.account.clone() });
                    }
                    app.client.send(Command::LogOut);
                    false
                }
                Some(false) => false,
                None => !modal.should_close(),
            }
        }
    };
    ctx.data_mut(|d| {
        d.remove::<(egui::ViewportId, Leaving)>(leaving_id());
        if open {
            d.insert_temp(leaving_id(), (window, question));
        }
    });
}

/// Steam always forgets the sign-in here. Aurora offers to keep the account in
/// its list. `Some`: answered.
fn sign_out_question(ui: &mut Ui, forget: &mut bool) -> Option<bool> {
    ui.set_width(s::dialog_width(ui.ctx(), 480.0));
    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
    s::dialog_body(ui, |ui| {
        s::dialog_title(ui, t!("Sign Out"), false);
        s::dialog_text(ui, if *forget {
            t!("Sign out? To come back you need your account name, your password and a Steam Guard code.")
        } else {
            t!("Sign out? The account stays in the list, and you can come back without your password.")
        });
    });
    ui.add_space(12.0);
    s::check(ui, forget, t!("Forget this account on this computer"));
    let picked = s::dialog_buttons(ui, &[(t!("Confirm"), s::Look::Blue, true), (t!("Cancel"), s::Look::Grey, true)]);
    picked.map(|i| i == 0)
}

/// A line in the middle of a dialog that wraps at `width`. Returns the height
/// of the lines after the first one.
fn centered(ui: &Ui, at: egui::Pos2, text: &str, font: egui::FontId, color: Color32, width: f32) -> f32 {
    let mut job = egui::text::LayoutJob::simple(text.to_owned(), font, color, width);
    job.halign = Align::Center;
    let text = ui.painter().layout_job(job);
    let more = text.rows.iter().skip(1).map(|r| r.size.y).sum();
    s::galley(ui.painter(), at, Align::Min, text, color);
    more
}

/// The other accounts of this computer. Returns whether it stays open.
fn change_account(app: &mut SteamApp, ctx: &egui::Context, others: &[client::SavedAccount]) -> bool {
    let modal = w::modal(ctx, egui::Id::unique("steam-change-account")).show(ctx, |ui| {
        let width = s::dialog_width(ui.ctx(), 600.0);
        ui.set_width(width);
        let corner = ui.max_rect().right_top() + egui::vec2(24.0, -24.0);
        let pick = s::dialog_body(ui, |ui| {
            let (from, width) = (ui.cursor().min, ui.available_width());
            let at = |y: f32| from + egui::vec2(width / 2.0, y);
            let mut y = centered(ui, at(17.0), t!("Change account"), w::font_bold(28.0), Color32::WHITE, width);
            y += centered(ui, at(52.0 + y), t!("Pick a saved account or add another one"), w::font(16.0), s::hex(0xb8bcbf), width);
            // Tiles under 40 points could not be told apart: they go on in another row.
            let (pick, tiles) = login_window::choose(ui, at(82.0 + y), width, others, 40.0);
            y += 82.0 + tiles + 19.0;
            y += login_window::ask_each_time(app, ui, at(y), width);
            ui.allocate_space(egui::vec2(width, y + 1.0));
            pick
        });
        (pick, s::close_cross(ui, corner))
    });
    let (pick, closed) = modal.inner;
    match pick {
        Some(login_window::Pick::Use(account)) => {
            app.client.send(Command::LogOut);
            login::sign_in_saved(app, account);
            false
        }
        Some(login_window::Pick::Add) => {
            app.client.send(Command::LogOut);
            login::add_account(app);
            false
        }
        Some(login_window::Pick::Forget(account)) => {
            login::forget(app, &account);
            // Without another one to choose the question would sign out at once.
            others.len() > 1
        }
        None => !closed && !modal.response.should_close(),
    }
}

/// The first menu, named "Steam" in Steam.
pub fn client(app: &mut SteamApp, ui: &mut Ui, actions: &mut Vec<Action>) {
    leave(ui, t!("Sign Out…"));
    connection(app, ui);
    s::menu_line(ui);
    if item(ui, t!("Check for Aurora updates…")) {
        crate::updater::check(ui.ctx().clone(), true);
    }
    s::menu_line(ui);
    page(ui, actions, t!("Restore game backup…|steam"), "library", Some("restore"));
    s::menu_line(ui);
    page(ui, actions, t!("Settings"), "settings", None);
    s::menu_line(ui);
    if item(ui, t!("Exit")) {
        app.request_exit(ui.ctx());
    }
}

/// Offline mode on or off. Both while Aurora looks for a connection.
fn connection(app: &SteamApp, ui: &mut Ui) {
    if app.state.link != Link::Online && item(ui, t!("Go Online…")) {
        app.client.send(Command::GoOnline);
    }
    if app.state.link != Link::Offline && item(ui, t!("Go Offline…")) {
        app.client.send(Command::GoOffline);
    }
}

pub fn view(app: &mut SteamApp, ui: &mut Ui, actions: &mut Vec<Action>) {
    page(ui, actions, t!("Library"), "library", None);
    page(ui, actions, t!("Hidden Games"), "library", Some("hidden"));
    page(ui, actions, t!("Soundtracks"), "library", Some("soundtracks"));
    page(ui, actions, t!("Downloads"), "downloads", None);
    s::menu_line(ui);
    if item(ui, if app.prefs.small_mode { t!("Large Mode|steam") } else { t!("Small Mode|steam") }) {
        actions.push(Action::ToggleSmallMode);
    }
    if item(ui, t!("Big Picture Mode")) {
        actions.push(Action::EnterBigPicture);
    }
    if let Some(runs) = steam_vr(&app.local, &app.state) {
        s::menu_line(ui);
        if item(ui, if runs { t!("Exit SteamVR") } else { t!("Start SteamVR") }) {
            toggle_steam_vr(app, ui.ctx(), runs, actions);
        }
    }
    s::menu_line(ui);
    if item_of(ui, Some(Feature::Friends), None, t!("Friends & Chat|steam")) {
        super::friends::open(app);
    }
    page(ui, actions, t!("Players|steam"), "community", Some("players"));
    page(ui, actions, t!("Game Servers"), "servers", None);
    page(ui, actions, t!("Inventory"), "inventory", None);
    page(ui, actions, t!("Update News|steam"), "library", Some("news"));
    s::menu_line(ui);
    page(ui, actions, t!("Recordings & Screenshots"), "screenshots", None);
}

const STEAM_VR: model::AppId = 250820;

/// Whether SteamVR runs, `None` while it is not installed. Steam also waits for
/// a headset; only SteamVR itself could tell Aurora about that.
pub fn steam_vr(local: &local::LocalState, state: &client::State) -> Option<bool> {
    local.games.iter().any(|g| g.app_id == STEAM_VR).then(|| state.running.contains(&STEAM_VR) || state.launching == Some(STEAM_VR))
}

pub fn toggle_steam_vr(app: &mut SteamApp, ctx: &egui::Context, runs: bool, actions: &mut Vec<Action>) {
    // A game in the headset ends with it, so that is asked first. Steam does not ask.
    if runs && app.state.playing.is_some_and(|id| id != STEAM_VR) {
        let env = Env { state: &app.state, local: &app.local, theme: &app.prefs.theme, zoom: app.prefs.zoom, client: &app.client, actions };
        app.registry.with_ext::<crate::builtin::library::Library, _>("library", env, |lib, _| lib.ask_stop(STEAM_VR));
    } else if runs {
        app.client.send(Command::StopGame { app_id: STEAM_VR });
    } else {
        app.route_link(ctx, &format!("steam://run/{STEAM_VR}"), actions);
    }
}

pub fn friends(app: &mut SteamApp, ui: &mut Ui, actions: &mut Vec<Action>) {
    if item(ui, &t!("View Friends List ({n} Online)", n = app.state.online_friend_count())) {
        super::friends::open(app);
    }
    s::menu_line(ui);
    page(ui, actions, t!("Add a Friend…"), "community", Some("add"));
    page(ui, actions, t!("Edit Profile Name/Avatar…"), "profile", Some("edit"));
    s::menu_line(ui);
    // Steam's four states, with a tick at the present one. It has no "Busy".
    let now = app.state.me().map(|p| p.state).unwrap_or_default();
    for state in [PersonaState::Online, PersonaState::Away, PersonaState::Invisible, PersonaState::Offline] {
        let label = if state == PersonaState::Away { t!("Away|steam").to_owned() } else { i18n::tr_dyn(state.label()) };
        if s::menu_check(ui, &label, state == now).clicked() {
            app.client.send(Command::SetPersonaState(state));
            ui.close();
        }
    }
}

pub fn games(app: &mut SteamApp, ui: &mut Ui, actions: &mut Vec<Action>) {
    page(ui, actions, t!("View Games Library"), "library", None);
    s::menu_line(ui);
    if item(ui, t!("Activate a Product on Steam…")) {
        app.activate = Some(Default::default());
    }
    web(ui, t!("Redeem a Steam Wallet Code…"), "https://store.steampowered.com/account/redeemwalletcode");
    web(ui, t!("Manage Gifts and Guest Passes…"), &format!("https://steamcommunity.com/profiles/{}/inventory/#pending_gifts", app.state.steam_id));
    page(ui, actions, t!("Add a Non-Steam Game to My Library…"), "library", Some("add"));
}

/// The pages of Valve about the law, with their names.
pub fn legal() -> [(&'static str, &'static str); 3] {
    [
        (t!("Privacy Policy"), "https://store.steampowered.com/privacy_agreement/"),
        (t!("Legal Information"), "https://store.steampowered.com/legal/"),
        (t!("Steam Subscriber Agreement"), "https://store.steampowered.com/subscriber_agreement/"),
    ]
}

/// Steam also has a test of its runtime here, which Aurora does not have.
pub fn help(ui: &mut Ui, actions: &mut Vec<Action>) {
    page(ui, actions, t!("Steam Support|steam"), "support", None);
    s::menu_line(ui);
    for (name, url) in legal() {
        web(ui, name, url);
    }
    s::menu_line(ui);
    if item(ui, t!("System Report")) {
        system_info::open(ui.ctx(), system_info::Page::Report);
    }
    if item(ui, t!("System Information")) {
        system_info::open(ui.ctx(), system_info::Page::System);
    }
    if item(ui, t!("Open the log folder")) {
        local::open_folder(&crate::diagnostics::log_folder());
    }
    s::menu_line(ui);
    page(ui, actions, t!("About Aurora"), "settings", Some("about"));
}

/// Whether there is a list under a tab, by the page of the tab.
pub fn has_tab_list(tab: &str) -> bool {
    matches!(tab, "store" | "library" | community_home::PAGE | "profile")
}

/// The list under a tab. What Aurora has no page for opens on the web.
pub fn tab_list(me: SteamId, tab: &str, ui: &mut Ui, actions: &mut Vec<Action>) {
    let mut open = |ui: &mut Ui, label: &str, target: &str, arg: Option<&str>| page(ui, actions, label, target, arg);
    match tab {
        "store" => {
            open(ui, t!("Featured|steam"), "store", None);
            open(ui, t!("Discovery Queue"), "store", Some("discovery"));
            open(ui, t!("Wishlist"), "store", Some("wishlist"));
            web(ui, t!("Personal Calendar"), "https://store.steampowered.com/personalcalendar");
            open(ui, t!("Points Shop|steam"), "store", Some("points"));
            web(ui, t!("News"), "https://store.steampowered.com/news/");
            open(ui, t!("Charts"), "store", Some("charts:"));
        }
        "library" => {
            open(ui, t!("Home|steam"), "library", None);
            open(ui, t!("Collections|steam"), "library", Some("collections"));
            s::menu_line(ui);
            open(ui, t!("Downloads"), "downloads", None);
        }
        community_home::PAGE => {
            open(ui, t!("Home|steam"), community_home::PAGE, None);
            open(ui, t!("Discussions|steam"), community_home::PAGE, Some("discussions"));
            open(ui, t!("Workshop|steam"), "workshop", None);
            open(ui, t!("Market"), crate::steam::market::PAGE, None);
            open(ui, t!("Broadcasts|steam"), community_home::PAGE, Some("broadcasts"));
        }
        "profile" => {
            open(ui, t!("Activity"), community_home::PAGE, Some("friends"));
            open(ui, t!("Profile"), "profile", None);
            open(ui, t!("Friends|steam"), "community", Some("friends"));
            open(ui, t!("Groups|steam"), "profile", Some("groups"));
            open(ui, t!("Content"), "user_files", Some(&format!("{me}/screenshots")));
            open(ui, t!("Badges"), "profile", Some("badges"));
            open(ui, t!("Inventory"), "inventory", None);
            web(ui, t!("Steam Replay|steam"), "https://store.steampowered.com/replay/");
        }
        _ => {}
    }
}

/// "Add a Game" in the bottom bar.
pub fn add_game(app: &mut SteamApp, ui: &mut Ui, actions: &mut Vec<Action>) {
    page(ui, actions, t!("Add a Non-Steam Game…"), "library", Some("add"));
    if item(ui, t!("Activate a Product on Steam…")) {
        app.activate = Some(Default::default());
    }
    page(ui, actions, t!("Browse the Steam Store for Games…"), "store", None);
}

/// The menu of the account button.
pub fn account(app: &mut SteamApp, button: &egui::Response, _t: &Theme, _me: &Persona, actions: &mut Vec<Action>) -> bool {
    s::menu_under(button, 0, |ui| account_entries(ui, &app.state, actions));
    true
}

fn account_entries(ui: &mut Ui, state: &client::State, actions: &mut Vec<Action>) {
    page(ui, actions, t!("View My Profile"), "profile", None);
    let details = Action::Navigate { page: "settings".into(), arg: Some("account-details".into()) };
    // Steam keeps these two closed as long as any limit applies.
    if parental::menu_item(ui, Some(Feature::Always), Some(Then::Go(details.clone())), |ui| s::menu_value(ui, t!("Account Details:"), &state.account)) {
        actions.push(details);
        ui.close();
    }
    const PREFERENCES: &str = "https://store.steampowered.com/account/preferences/";
    if item_of(ui, Some(Feature::Always), Some(Then::Url(PREFERENCES.into())), t!("Store Preferences")) {
        crate::links::open_http(PREFERENCES);
    }
    // Steam opens the page that adds funds to it.
    const FUNDS: &str = "https://store.steampowered.com/steamaccount/addfunds";
    if parental::menu_item(ui, Some(Feature::Store), Some(Then::Url(FUNDS.into())), |ui| s::menu_value(ui, t!("View My Wallet"), &money(state))) {
        crate::links::open_http(FUNDS);
        ui.close();
    }
    s::menu_line(ui);
    leave(ui, t!("Sign Out of Account…"));
}

/// What is in the wallet, and what Steam has not released yet.
fn money(state: &client::State) -> String {
    let Some((balance, currency)) = state.wallet else { return String::new() };
    let amount = model::format_money(balance, currency);
    match state.wallet_pending {
        0 => amount,
        pending => t!("{amount} ({pending} pending)", amount = amount, pending = model::format_money(pending, currency)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Rect, Shape, vec2};

    /// The texts that `add` paints, from top to bottom.
    fn texts(mut add: impl FnMut(&mut Ui)) -> Vec<String> {
        let ctx = egui::Context::default();
        ui::install_fonts(&ctx);
        Theme { widget_style: ui::WidgetStyle::Steam, ..Theme::nevko() }.apply(&ctx);
        let screen = Rect::from_min_size(egui::Pos2::ZERO, vec2(400.0, 600.0));
        let mut out = ctx.run_ui(egui::RawInput { screen_rect: Some(screen), ..Default::default() }, |ui| add(ui));
        out.textures_delta.clear();
        out.shapes.iter().filter_map(|s| if let Shape::Text(t) = &s.shape { Some(t.galley.text().to_owned()) } else { None }).collect()
    }

    #[test]
    fn the_lists_under_the_tabs_are_those_of_steam() {
        let list = |tab: &str| texts(|ui| tab_list(1, tab, ui, &mut Vec::new())).join(", ");
        assert_eq!(list("store"), "Featured, Discovery Queue, Wishlist, Personal Calendar, Points Shop, News, Charts");
        assert_eq!(list("library"), "Home, Collections, Downloads");
        assert_eq!(list(community_home::PAGE), "Home, Discussions, Workshop, Market, Broadcasts");
        assert_eq!(list("profile"), "Activity, Profile, Friends, Groups, Content, Badges, Inventory, Steam Replay");
        assert!(["store", "library", community_home::PAGE, "profile"].into_iter().all(has_tab_list) && !has_tab_list("plugins"));
    }

    #[test]
    fn a_closed_title_stands_where_the_open_one_does() {
        let mut places = Vec::new();
        for closed in [false, true] {
            texts(|ui| {
                ui.horizontal(|ui| {
                    if closed {
                        dim_title(ui, "Friends", 30.0);
                    } else {
                        s::title_menu(ui, "Friends", None, 30.0, |_| ());
                    }
                    places.push(ui.min_rect());
                });
            });
        }
        assert_eq!(places.first(), places.last());
    }

    #[test]
    fn steam_vr_is_offered_once_it_is_installed() {
        let (mut local, mut state) = (local::LocalState::default(), client::State::default());
        assert_eq!(steam_vr(&local, &state), None);
        local.games.push(model::InstalledGame {
            app_id: STEAM_VR, name: "SteamVR".into(), install_dir: "/none".into(), library: "/none".into(), size_on_disk: 0,
            last_updated: None, last_update_bytes: None, last_played: None, playtime_minutes: None, state: model::InstallState::Installed,
        });
        assert_eq!(steam_vr(&local, &state), Some(false));
        // It runs on behind the games in the headset, and after them.
        for event in [client::Event::GameStarted { app_id: STEAM_VR }, client::Event::GameStarted { app_id: 546560 }, client::Event::GameStopped { app_id: 546560 }] {
            state.apply(&event);
            assert_eq!(steam_vr(&local, &state), Some(true), "{event:?}");
        }
        state.apply(&client::Event::GameStopped { app_id: STEAM_VR });
        assert_eq!(steam_vr(&local, &state), Some(false));
    }

    #[test]
    fn the_account_menu_tells_what_is_in_the_wallet() {
        let mut state = client::State { account: "demo".into(), wallet: Some((1234, 1)), wallet_pending: 250, ..Default::default() };
        let shown = |state: &client::State| texts(|ui| account_entries(ui, state, &mut Vec::new()));
        assert_eq!(shown(&state), [
            "View My Profile", "Account Details:demo", "Store Preferences", "View My Wallet$12.34 ($2.50 pending)",
            "Change Account…", "Sign Out of Account…",
        ]);
        state.wallet_pending = 0;
        assert_eq!(shown(&state)[3], "View My Wallet$12.34");
        state.wallet = None;
        assert_eq!(money(&state), "");
    }

    #[test]
    fn signing_out_says_what_it_does_with_the_account() {
        for (mut forget, told) in [(true, "you need your account name"), (false, "stays in the list")] {
            let shown = texts(|ui| assert_eq!(sign_out_question(ui, &mut forget), None));
            assert!(shown[1].contains(told), "{shown:?}");
            assert_eq!((shown[0].as_str(), &shown[2..]), ("Sign Out", ["Forget this account on this computer", "Cancel", "Confirm"].map(String::from).as_slice()));
        }
    }

    #[test]
    fn a_question_before_leaving_forgets_the_account_as_steam_does() {
        let ctx = egui::Context::default();
        let asked = |ctx: &egui::Context| ctx.data(|d| d.get_temp::<(egui::ViewportId, Leaving)>(leaving_id())).map(|q| q.1);
        assert_eq!(asked(&ctx), None);
        ask_to_leave(&ctx, false);
        assert_eq!(asked(&ctx), Some(Leaving::SignOut { forget: true }));
        ask_to_leave(&ctx, true);
        assert_eq!(asked(&ctx), Some(Leaving::Change));
        // The session ended while it was open.
        stay(&ctx);
        assert_eq!(asked(&ctx), None);
    }
}
