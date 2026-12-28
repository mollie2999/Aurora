//! The settings: the list at the left and the pages. A child module of
//! `builtin::settings`. Pages that need the private state of another built-in
//! page are child modules of that one: `settings_downloads.rs`,
//! `settings_family.rs`, `settings_library.rs`, `settings_plugins.rs`,
//! `settings_store.rs` and, for the updates of Aurora, `update.rs`.
//!
//! Steam's pages come first, in its order. What only Aurora has stands after
//! Steam's settings of a page, or on a page at the end of the list.

use super::*;
use crate::builtin::settings_account::{AccountPages, AccountView};
use crate::overlay_keys::{Ask, Chord, OverlayKeys, Which};
use crate::builtin::storage_ui::{RestoreDialog, StorageDialog};
use crate::steam::glyphs::{self as g, Glyph};
use crate::steam::settings_window::{self as window, Entry};
use crate::steam::system_info;
use egui::{Color32, Rect, pos2};
use ui::steam_style as s;

#[path = "settings_devices.rs"]
mod devices;
#[path = "settings_music.rs"]
mod music;
#[path = "settings_notifications.rs"]
mod notifications;
#[path = "settings_storage.rs"]
mod storage;
#[path = "settings_voice.rs"]
mod voice;

/// Where Steam manages the authenticator, its backup codes and the devices.
const STEAM_GUARD: &str = "https://store.steampowered.com/twofactor/manage";

pub(super) use notifications::WEBSITE as NOTIFICATIONS_WEBSITE;

/// What this view remembers between frames.
#[derive(Default)]
pub(super) struct State {
    devices: devices::State,
    notifications: notifications::State,
    storage: storage::State,
    voice: voice::State,
}

impl State {
    pub(super) fn on_event(&mut self, event: &client::Event, ctx: &mut Ctx) {
        self.devices.on_event(event, ctx);
    }
}

fn entries() -> Vec<Entry<'static, Section>> {
    let page = |section, name, glyph| Entry::Page(section, name, Some(glyph));
    let mut list = vec![
        page(Section::Account, t!("Account"), g::ACCOUNT),
        page(Section::Friends, t!("Friends & Chat|steam"), g::CONTACTS),
        page(Section::Family, t!("Family"), g::FAMILY),
        page(Section::Security, t!("Security"), g::SHIELD),
        Entry::Line,
        page(Section::Notifications, t!("Notifications"), g::NOTICE),
        page(Section::Interface, t!("Interface"), g::SCREEN),
        page(Section::Store, t!("Store"), g::CART),
        page(Section::Library, t!("Library"), g::GRID),
        page(Section::Downloads, t!("Downloads"), g::SAVE),
        page(Section::Folders, t!("Storage"), g::DRIVE),
        page(Section::Cloud, t!("Cloud"), g::CLOUD_SYNC),
        page(Section::Overlay, t!("In Game|steam"), g::PLAYING),
    ];
    if cfg!(not(windows)) {
        list.push(page(Section::Compatibility, t!("Compatibility"), g::WRENCH));
    }
    list.extend([
        page(Section::Accessibility, t!("Accessibility"), g::ACCESS),
        Entry::Line,
        page(Section::Controller, t!("Controller|steam"), g::CONTROLLER),
        page(Section::Voice, t!("Voice"), g::MICROPHONE),
        page(Section::RemotePlay, t!("Remote Play"), g::CAST),
        page(Section::Music, t!("Music"), g::DISC),
        Entry::Line,
        page(Section::Appearance, t!("Appearance"), g::PALETTE),
        page(Section::Plugins, t!("Plugins"), g::PLUG),
        page(Section::About, t!("About"), g::ABOUT),
    ]);
    list
}

impl Settings {
    /// The list and the page that is open. The window around them is in
    /// `settings_window.rs`; the overlay in a game shows them without it.
    pub(crate) fn steam_page(&mut self, ui: &mut Ui, t: &Theme, ctx: &mut Ctx) -> bool {
        let list = entries();
        if let Some(section) = window::list(ui, t!("Aurora Settings"), &list, self.section) {
            self.section = section;
            self.acct.open(AccountView::Home);
        }
        if self.section != Section::Security {
            self.steam.devices.left();
        }
        if self.section != Section::Notifications {
            self.steam.notifications.left();
        }
        if self.section != Section::Voice {
            self.steam.voice.left(ctx);
        }
        let name = list.iter().find_map(|e| if let Entry::Page(section, name, _) = e { (*section == self.section).then_some(*name) } else { None });
        let (title, back) = match self.acct.view {
            _ if self.section != Section::Account => (name.unwrap_or_default(), None),
            AccountView::Home => (t!("Account"), None),
            AccountView::Details => (t!("Account Details|steam"), Some(t!("Account"))),
            AccountView::Purchases => (t!("Purchase history"), Some(t!("Account"))),
            AccountView::Licenses => (t!("Licenses and product key activations"), Some(t!("Account"))),
        };
        let part = self.section.part(self.acct.view != AccountView::Home);
        if self.section == Section::Folders {
            // As in Steam this page is empty while it is closed, and says so at once.
            let told = egui::Id::unique("settings-storage-closed");
            if crate::parental::closed(ui.ctx(), part).is_some() {
                window::fixed_page(ui, title, |_| {});
                if !ui.data_mut(|d| std::mem::replace(d.get_temp_mut_or_default(told), true)) {
                    crate::parental::opens(ui.ctx(), part, None);
                }
                return true;
            }
            window::fixed_page(ui, title, |ui| self.steam.storage.show(ui, t, ctx, &mut self.restore));
            return true;
        }
        ui.data_mut(|d| d.remove_temp::<bool>(egui::Id::unique("settings-storage-closed")));
        let clicked = window::page(ui, title, back, |ui| crate::parental::settings(ui, part, |ui| match self.section {
            Section::Account if self.acct.view != AccountView::Home => self.acct.show(ui, t, ctx),
            Section::Account => account(ui, t, ctx, &mut self.acct),
            Section::Friends => friends(ui, ctx, &self.flags),
            Section::Family => self.acct.steam_family(ui, t, ctx),
            Section::Security => {
                security(ui, ctx, &mut self.acct);
                devices::show(ui, ctx, &mut self.steam.devices);
            }
            Section::Notifications => notifications::show(ui, ctx, &self.flags, &mut self.steam.notifications),
            Section::Interface => interface(ui, ctx, &self.flags, &mut self.handler),
            Section::Store => _ = ctx.settings_for("store", ui),
            Section::Library => _ = ctx.settings_for("library", ui),
            Section::Downloads => _ = ctx.settings_for("downloads", ui),
            Section::Folders => {}
            Section::Cloud => cloud(ui, &self.flags),
            Section::Overlay => in_game(ui, t, ctx, &self.flags, &mut self.ask_keys),
            Section::Compatibility => {
                compatibility(ui);
                #[cfg(target_os = "linux")]
                crate::builtin::tools::section(ui, t, ctx);
            }
            Section::Accessibility => accessibility(ui, ctx, &self.flags),
            Section::Controller => self.controller.steam_show(ui, t, ctx),
            Section::Voice => voice::show(ui, ctx, &mut self.steam.voice),
            Section::RemotePlay => remote_play(ui, ctx),
            Section::Music => music::show(ui),
            Section::Appearance => appearance(ui, t, ctx, &self.themes, &mut self.confirm_uninstall),
            Section::Plugins => _ = ctx.settings_for("plugins", ui),
            Section::About => about(ui),
        }));
        if clicked {
            self.acct.open(AccountView::Home);
        }
        true
    }
}

/// Change the shared options from a page.
fn edit(flags: &SharedFlags, change: impl FnOnce(&mut AppFlags)) {
    let mut now = *flags.lock().unwrap();
    change(&mut now);
    *flags.lock().unwrap() = now;
}

/// One setting with a button. True when it was clicked.
fn button(ui: &mut Ui, label: &str, help: &str, name: &str) -> bool {
    s::setting(ui, label, help, |ui| s::card_button(ui, name).clicked())
}

/// [`button`] for something with a value of its own, beside the label.
fn value_button(ui: &mut Ui, label: &str, value: &str, name: &str) -> bool {
    s::setting_value(ui, label, value, |ui| s::card_button(ui, name).clicked())
}

// ---------- Remote Play ----------

/// Steam's switches for sending games from this computer are not here: only
/// Valve's client can do that. It can also play the games of another computer
/// here, and so can Valve's Steam Link app.
fn remote_play(ui: &mut Ui, ctx: &mut Ctx) {
    s::group_title(ui, t!("Computers & Devices"));
    let help = t!("Play the games of another computer here, in Valve's Steam Link app. If it isn't installed, its page opens in your browser.");
    if button(ui, t!("Steam Link"), help, t!("Open")) {
        ctx.act(extensions::Action::HandOver(client::Errand::SteamLink));
    }
    s::group_title(ui, t!("Learn More|steam"));
    if button(ui, t!("Learn More about Remote Play"), "", t!("View FAQ")) {
        web("https://help.steampowered.com/faqs/view/0689-74B8-92AC-10F2");
    }
}

// ---------- account ----------

fn account(ui: &mut Ui, t: &Theme, ctx: &mut Ctx, pages: &mut AccountPages) {
    let state = ctx.state;
    let me = state.persona(state.steam_id);
    let profile = state.profiles.get(&state.steam_id);
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 94.0), Sense::hover());
    // The row has no card, but its content stands where that of a card does.
    let inner = row.shrink2(vec2(s::card_sides(ui) as f32, 0.0));
    let picture = Rect::from_min_size(inner.min + vec2(13.0, 16.0), vec2(52.0, 52.0));
    s::avatar_in(ui, picture, &model::art::avatar_full(me.avatar_hash.as_deref()), None);
    if let Some(frame) = profile.and_then(|p| p.avatar_frame.as_deref()) {
        w::paint_cover_animated(ui, picture.expand(5.0), frame, egui::CornerRadius::ZERO, 15.0);
    }
    let name = if state.persona_name.is_empty() { &me.name } else { &state.persona_name };
    let color = crate::shell::status_color(t, &me);
    let left = inner.left() + 78.0;
    let side = inner.with_min_y(inner.top() + 12.0);
    let mut side = ui.new_child(egui::UiBuilder::new().max_rect(side).layout(Layout::right_to_left(Align::Min)));
    if s::card_button(&mut side, t!("View Profile|steam")).clicked() {
        ctx.navigate("profile", None);
    }
    let room = side.min_rect().left() - 12.0 - left;
    let dim = w::mix(t.bg, color, 0.63);
    let name = s::cut(ui.painter(), name, w::font(14.0), color, room);
    s::galley(ui.painter(), pos2(left, row.top() + 34.5), Align::Min, name, color);
    let line = s::cut(ui.painter(), &crate::builtin::settings_account::doing(state, &me), w::font(12.0), dim, room);
    s::galley(ui.painter(), pos2(left, row.top() + 50.0), Align::Min, line, dim);

    let balance = state.wallet.map(|(b, c)| t!("Current Balance: {amount}|steam", amount = model::format_money(b, c))).unwrap_or_default();
    let clicked = tiles(ui, [
        (g::CARD, t!("Add Funds|steam"), &balance),
        (g::PRIVACY, t!("Privacy Settings|steam"), t!("Profile, Games, Inventory, Etc")),
        (g::PENCIL, t!("Account Details|steam"), t!("Store, Security, Family, Devices")),
    ]);
    match clicked {
        Some(0) => _ = web("https://store.steampowered.com/steamaccount/addfunds"),
        Some(1) => ctx.navigate("profile", Some("edit/privacy".into())),
        Some(_) => pages.open(AccountView::Details),
        None => {}
    }

    let code = (state.steam_id & 0xFFFF_FFFF).to_string();
    if value_button(ui, t!("Friend Code"), &code, t!("Add Friends|steam")) {
        ctx.navigate("community", None);
    }
    let email = match &state.email {
        Some((email, true)) => email.clone(),
        Some((email, false)) => format!("{email} ({})", t!("not verified")),
        None => String::new(),
    };
    if value_button(ui, t!("Email Address|steam"), &email, t!("Change Email Address|steam")) {
        web("https://help.steampowered.com/wizard/HelpChangeEmail");
    }
    let vac = match profile {
        Some(p) if p.vac_banned => t!("VAC Ban(s) on Account"),
        Some(_) => t!("No VAC Bans on account"),
        None => "",
    };
    if value_button(ui, t!("VAC Status|steam"), vac, t!("Learn More|steam")) {
        web("https://help.steampowered.com/faqs/view/647C-5CC1-7EA9-3C29");
    }

    s::group_title(ui, t!("More|steam"));
    if button(ui, t!("Purchase history"), t!("Purchases, gifts, refunds, wallet and Market"), t!("View|steam")) {
        pages.open(AccountView::Purchases);
    }
    if button(ui, t!("Licenses and product key activations"), t!("Everything on your account and how you got it"), t!("View|steam")) {
        pages.open(AccountView::Licenses);
    }
    if value_button(ui, t!("Account name"), &format!("{} · {} · {}", state.account, state.steam_id, state.country), t!("Sign Out…")) {
        crate::steam::menus::ask_to_leave(ui.ctx(), false);
    }
}

/// Three cards side by side, each with a large glyph, a name and a line under
/// it. Returns which one was clicked.
fn tiles(ui: &mut Ui, tiles: [(Glyph, &str, &str); 3]) -> Option<usize> {
    let all = ui.available_rect_before_wrap();
    let width = ((all.width() - 27.0) / 3.0).max(60.0);
    let help = tiles.map(|(_, _, text)| {
        let mut job = egui::text::LayoutJob::simple(text.to_owned(), w::font(12.0), s::TEXT_DIM, width - 24.0);
        job.halign = Align::Center;
        job.sections.iter_mut().for_each(|s| s.format.line_height = Some(20.0));
        ui.painter().layout_job(job)
    });
    let lines = |text: &egui::Galley| text.rows.len().max(1) as f32;
    let height = 95.0 + 20.0 * help.iter().map(|text| lines(text)).fold(1.0, f32::max);
    let (row, ground) = ui.allocate_exact_size(vec2(all.width(), height), Sense::hover());
    let mut clicked = None;
    for (i, ((glyph, label, _), help)) in tiles.into_iter().zip(help).enumerate() {
        let card = Rect::from_min_size(row.min + vec2(9.0 + (width + 9.0) * i as f32, 0.0), vec2(width, height));
        let resp = ui.interact(card, ground.id.with(i), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
        let k = ui.ctx().animate_bool_with_time(resp.id.with("over"), resp.hovered(), 0.2);
        ui.painter().rect_filled(card, 2.0, w::mix(s::CARD, s::MENU, k));
        s::focus(ui, &resp, card, 2.0);
        let top = card.top() + (height - 95.0 - 20.0 * lines(&help)) / 2.0;
        let x = card.center().x;
        g::paint(ui, Rect::from_center_size(pos2(x, top + 34.5), vec2(40.0, 40.0)), glyph, Color32::WHITE);
        let label = s::cut(ui.painter(), label, w::font(14.0), Color32::WHITE, width - 16.0);
        s::galley(ui.painter(), pos2(x, top + 79.0), Align::Center, label, Color32::WHITE);
        ui.painter().galley(pos2(x, top + 88.0), help, s::TEXT_DIM);
        if resp.clicked() {
            clicked = Some(i);
        }
    }
    s::gap(ui, 11.0);
    clicked
}

// ---------- friends, security ----------

fn friends(ui: &mut Ui, ctx: &mut Ctx, flags: &SharedFlags) {
    edit(flags, |f| {
        let labels: Vec<(Option<model::PersonaState>, String)> =
            std::iter::once(None).chain(model::PersonaState::SELECTABLE.map(Some)).map(|state| (state, startup_status_label(state))).collect();
        let options: Vec<_> = labels.iter().map(|(state, label)| (*state, label.as_str())).collect();
        s::setting(ui, t!("Status when Aurora starts"), t!("With Invisible, friends see you as offline, and you can still chat."), |ui| {
            s::choose(ui, &mut f.startup_status, &options)
        });
    });
    let code = (ctx.state.steam_id & 0xFFFF_FFFF).to_string();
    if value_button(ui, t!("Friend Code"), &code, t!("Copy")) {
        ui.ctx().copy_text(code);
        ctx.toast(t!("Friend code copied"));
    }
    if value_button(ui, t!("Friends|steam"), &ctx.state.friend_count().to_string(), t!("Open friends list|steam")) {
        ctx.navigate("community", None);
    }
    if button(ui, t!("Who can see your status and send invites"), "", t!("Privacy Settings|steam")) {
        ctx.navigate("profile", Some("edit/privacy".into()));
    }
    s::group_title(ui, t!("Chat"));
    edit(flags, |f| _ = s::setting_switch(ui, t!("Disable animated room effects"), "", &mut f.still_room_effects));
}

fn security(ui: &mut Ui, ctx: &mut Ctx, pages: &mut AccountPages) {
    pages.ask_security(ctx);
    if value_button(ui, t!("Account Name:"), &ctx.state.account, t!("Change Password|steam")) {
        web("https://help.steampowered.com/wizard/HelpChangePassword");
    }
    if button(ui, t!("This PC"), t!("Saved sign-in for this account is stored on this PC"), t!("Sign Out…")) {
        crate::steam::menus::ask_to_leave(ui.ctx(), false);
    }

    s::group_title(ui, t!("Steam Guard"));
    let known = ctx.state.account_security.as_ref().and_then(|s| s.as_ref().ok());
    let guard = match known {
        Some(s) if s.authenticator => match s.authenticator_since {
            Some(since) => t!("Since {date}, sign-ins need a second step in the Steam Mobile App", date = ui::date(since)),
            None => t!("Sign-ins need a second step in the Steam Mobile App").to_string(),
        },
        Some(s) if s.steam_guard => match s.steam_guard_since {
            Some(since) => t!("Steam Guard has been on since {date}", date = ui::date(since)),
            None => t!("Steam Guard is on").to_string(),
        },
        Some(_) => t!("Steam Guard not enabled").to_string(),
        None => t!("Protects your account with codes from the Steam Mobile app").to_string(),
    };
    if button(ui, t!("Steam Guard"), &guard, t!("Manage Steam Guard")) {
        web(STEAM_GUARD);
    }
    if known.is_some_and(|s| s.authenticator)
        && button(ui, t!("Backup Steam Guard Codes"), t!("These codes let you sign in when you don't have your authenticator at hand."), t!("Get Backup Codes"))
    {
        web(STEAM_GUARD);
    }
    if button(ui, t!("Deauthorize All Devices"), t!("Ends your session on every device where you signed in, this one included."), t!("Deauthorize Devices")) {
        web(STEAM_GUARD);
    }
}

// ---------- interface ----------

fn interface(ui: &mut Ui, ctx: &mut Ctx, flags: &SharedFlags, handler: &mut Option<bool>) {
    let mut language = i18n::language();
    let languages = i18n::Lang::ALL.map(|l| (l, l.native_name()));
    if s::setting(ui, t!("Aurora Language"), t!("Language of the menus and texts"), |ui| s::choose(ui, &mut language, &languages)) {
        ctx.act(Action::SetLanguage(language.code().into()));
    }
    #[cfg(target_os = "linux")]
    if crate::desktop_entry::supported() {
        use crate::desktop_entry::{autostart, set_autostart};
        let was = autostart();
        let (mut on, mut tray) = (was.is_some(), was.unwrap_or_default());
        s::setting_switch(ui, t!("Open Aurora when the computer starts"), t!("Your desktop starts it after you sign in. A window manager on its own, like Hyprland or Sway, may need its own setting."), &mut on);
        if on {
            s::setting_switch(ui, t!("Start in the tray"), t!("The window stays closed until you open it from the tray icon."), &mut tray);
        }
        let now = on.then_some(tray);
        if now != was && let Err(e) = set_autostart(now) {
            ctx.toast(i18n::tr_dyn(&e));
        }
    }
    edit(flags, |f| {
        s::setting_switch(ui, t!("Open Aurora in Big Picture Mode"), "", &mut f.bigpicture_start);
        s::setting_switch(ui, t!("Aurora shows your accounts at every start"), "", &mut f.ask_account);
        s::setting_switch(ui, t!("Close to tray"), t!("Keep Aurora running in the system tray when you close the window."), &mut f.close_to_tray);
        s::setting_switch(ui, t!("Use the system title bar"), t!("Show your system's title bar and window borders instead of Aurora's own."), &mut f.system_title_bar);
        #[cfg(target_os = "linux")]
        {
            use crate::links::WebPages;
            let options = [
                (WebPages::Own, t!("Aurora's own pages first")),
                (WebPages::Steam, t!("Steam's pages")),
                (WebPages::Window, t!("In a second window")),
                (WebPages::Browser, t!("In the browser")),
            ];
            // Two lines beside the list, as the longest texts of Steam's own settings.
            let help = match f.web_pages {
                WebPages::Own => t!("What Aurora doesn't draw itself opens in the main window."),
                WebPages::Steam => t!("Steam's store, community and profiles. An open page takes about 0.7 GB of memory."),
                WebPages::Window => t!("What Aurora doesn't draw itself opens in a second window."),
                WebPages::Browser => t!("What Aurora doesn't draw itself opens in your browser, with a sign-in of its own."),
            };
            let row = ui.scope(|ui| s::setting(ui, t!("Steam's web pages"), help, |ui| s::choose(ui, &mut f.web_pages, &options))).response.rect;
            if f.web_pages != WebPages::Browser {
                let row = ui.interact(row, ui.scope_id().with("web-pages"), egui::Sense::hover());
                s::tip_under(row, t!("You pay in a second window, which names the site of PayPal or your bank. Without WebKitGTK the browser is used. Answers about cookies and your age are forgotten when you sign out."));
            }
        }
    });
    #[cfg(target_os = "linux")]
    let can_handle = crate::desktop_entry::supported();
    #[cfg(not(target_os = "linux"))]
    let can_handle = true;
    if can_handle {
        steam_links(ui, ctx, handler);
    }
}

// ---------- cloud, in game, compatibility, accessibility ----------

fn cloud(ui: &mut Ui, flags: &SharedFlags) {
    edit(flags, |f| {
        s::setting_switch(ui, t!("Enable Steam Cloud"), t!("Keeps your saves in Steam Cloud for the games that support it"), &mut f.cloud);
    });
}

fn in_game(ui: &mut Ui, t: &Theme, ctx: &mut Ctx, flags: &SharedFlags, ask: &mut Option<Ask>) {
    let usual = OverlayKeys::default();
    edit(flags, |f| {
        s::group_title(ui, t!("Aurora Overlay"));
        s::setting_switch(ui, t!("Use the Aurora Overlay in games"), "", &mut f.overlay_enabled);
        if key_button(ui, t!("Overlay shortcut key(s)"), f.overlay_keys.overlay) {
            *ask = Some(Ask::new(Which::Overlay, f.overlay_keys));
        }
        if f.overlay_keys != usual && button(ui, t!("Usual shortcut keys"), &usual.names(), t!("Reset")) {
            f.overlay_keys = usual;
        }
        let (keys, shot) = (f.overlay_keys.overlay.label(), f.overlay_keys.screenshot.label());
        let help = t!("Press {keys} (or the controller Guide button) while playing to open the overlay: friends, chat, achievements, guides, discussions, screenshots and per-game notes. Press {shot} to take a screenshot.", keys = keys, shot = shot);
        if button(ui, t!("Preview overlay"), &help, t!("Show")) {
            ctx.act(Action::ToggleOverlay);
        }
        s::group_title(ui, t!("Overlay Performance Monitor"));
        let corners = FpsCorner::ALL.map(|c| (c, c.label()));
        s::setting(ui, t!("Show performance monitor"), t!("The number of frames per second, in a corner of the game."), |ui| s::choose(ui, &mut f.fps_counter, &corners));
        if f.fps_counter != FpsCorner::Off {
            s::setting_switch(ui, t!("High contrast color"), "", &mut f.fps_high_contrast);
        }
        s::group_title(ui, t!("Screenshots|steam"));
        if key_button(ui, t!("Take a screenshot"), f.overlay_keys.screenshot) {
            *ask = Some(Ask::new(Which::Screenshot, f.overlay_keys));
        }
        crate::overlay_keys::ask(ui.ctx(), t, ask, &mut f.overlay_keys);
    });
}

/// A setting whose button shows the keys that are chosen. True when it was clicked.
fn key_button(ui: &mut Ui, label: &str, keys: Chord) -> bool {
    s::setting(ui, label, "", |ui| {
        let margin = egui::Margin::symmetric(0, 2);
        egui::Frame::new().inner_margin(margin).show(ui, |ui| s::button_sized(ui, &keys.label(), s::Look::Card, 34.0, 13.0, 116.0).clicked()).inner
    })
}

/// Which Proton runs Windows games.
fn compatibility(ui: &mut Ui) {
    s::group_title(ui, t!("Steam Play"));
    let builds = client::proton_builds();
    let mut options = vec![(None, t!("Automatic"))];
    options.extend(builds.iter().enumerate().map(|(i, (_, name))| (Some(i), name.as_str())));
    let chosen = client::proton_override();
    let mut pick = chosen.as_ref().map(|name| builds.iter().position(|b| b.0 == *name).unwrap_or(builds.len()));
    if pick == Some(builds.len()) {
        // Chosen before, and removed since.
        options.push((pick, chosen.as_deref().unwrap_or_default()));
    }
    let help = t!("Which Proton runs your Windows games (including Steam-DRM games). Automatic follows Steam's own choice per game.");
    if s::setting(ui, t!("Default compatibility tool:"), help, |ui| s::choose(ui, &mut pick, &options)) {
        client::set_proton_override(pick.and_then(|i| builds.get(i)).map(|b| b.0.clone()));
    }
}

fn accessibility(ui: &mut Ui, ctx: &mut Ctx, flags: &SharedFlags) {
    // A live zoom would move the slider away from the pointer: while it is
    // dragged it shows a draft, which counts once it is let go.
    let id = egui::Id::unique("steam-zoom-draft");
    let mut zoom: f32 = ui.data(|d| d.get_temp(id)).unwrap_or(ctx.zoom);
    let ends = Some([t!("Smaller Text"), t!("Larger text")]);
    let shown = format!("{:.0} %", zoom * 100.0);
    let r = s::setting_slider(ui, t!("UI Scale"), "", &shown, &mut zoom, 0.8..=1.6, 0.05, Some(1.0), ends);
    if r.dragged() || r.is_pointer_button_down_on() {
        ui.data_mut(|d| d.insert_temp(id, zoom));
    } else {
        ui.data_mut(|d| d.remove::<f32>(id));
        if (zoom - ctx.zoom).abs() > 0.001 {
            ctx.act(Action::SetZoom(zoom));
        }
    }
    edit(flags, |f| {
        let shown = format!("{} ×", i18n::decimal(f.scroll_speed as f64, 2));
        s::setting_slider(ui, t!("Scroll speed"), t!("How far the mouse wheel and touchpad scroll."), &shown, &mut f.scroll_speed, 0.5..=5.0, 0.25, None, None);
        s::setting_switch(ui, t!("Smooth scrolling"), t!("Glide each mouse wheel step over a few frames. Off: the page jumps the whole step at once."), &mut f.smooth_scroll);
        s::setting_switch(ui, t!("Limit to 60 fps"), t!("Draw the window at most 60 times a second, even on faster monitors. Uses less CPU and GPU while scrolling or animating."), &mut f.cap_fps);
    });
}

fn steam_links(ui: &mut Ui, ctx: &mut Ctx, handler: &mut Option<bool>) {
    let mut on = *handler.get_or_insert_with(crate::links::is_default_handler);
    let help = t!("Store buttons, desktop shortcuts and links on web pages will open here. A link like steam://rungameid/570 starts the game without asking again. Aurora can't follow some of Steam's links, such as game invites, and says so. Turning it off gives them all back to the official Steam client.");
    if s::setting_switch(ui, t!("Open steam:// links with Aurora"), help, &mut on) {
        match if on { crate::links::register() } else { crate::links::unregister() } {
            Ok(()) => ctx.toast(if on { t!("steam:// links now open in Aurora") } else { t!("steam:// links handed back") }),
            Err(e) => ctx.toast(i18n::tr_dyn(&e)),
        }
        *handler = None;
    }
}

// ---------- appearance ----------

fn appearance(ui: &mut Ui, t: &Theme, ctx: &mut Ctx, themes_state: &crate::app::SharedThemeManager, confirm: &mut Option<String>) {
    let (dir, active, installed, broken, missing, error) = {
        let st = themes_state.lock().unwrap();
        let script = st.manager.resolved.as_ref().and_then(|r| r.script_error.clone().or_else(|| r.script.as_ref().and_then(|s| s.error().map(str::to_string))));
        (
            st.manager.themes_dir.clone(),
            st.manager.active_id.clone(),
            st.manager.installed.clone(),
            st.manager.broken.clone(),
            !st.manager.missing_bundled_themes().is_empty(),
            st.last_error.clone().or(script),
        )
    };
    if let Some(error) = error {
        theme_warning_banner(ui, t, t!("Theme error"), &error);
        s::gap(ui, 6.0);
    }

    // The default look first, then the installed themes.
    let mut activate = None;
    let mut uninstall = None;
    if theme_row(ui, t!("Default (Aurora)"), &[], t!("Aurora's built-in default interface and layout."), active.is_none(), |_| {}) {
        activate = Some(None);
    }
    for theme in &installed {
        let meta = &theme.manifest.meta;
        let by = if meta.author.is_empty() { String::new() } else { t!("by {author}", author = meta.author) };
        let help = [by.as_str(), meta.description.as_str()].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(". ");
        let marks = [(themes::is_bundled_theme(&meta.id), t!("built-in|theme")), (theme.has_layout, t!("own layout|theme")), (theme.has_script, t!("script|theme"))];
        let marks: Vec<_> = std::iter::once(meta.version.as_str()).chain(marks.iter().filter(|mark| mark.0).map(|mark| mark.1)).collect();
        let clicked = theme_row(ui, &meta.name, &marks, &help, active.as_deref() == Some(meta.id.as_str()), |ui| {
            if confirm.as_deref() != Some(meta.id.as_str()) {
                if s::card_button(ui, t!("Uninstall")).clicked() {
                    *confirm = Some(meta.id.clone());
                }
                return;
            }
            if s::card_button(ui, t!("Cancel")).clicked() {
                *confirm = None;
            }
            if s::button_sized(ui, t!("Uninstall"), s::Look::Red, 34.0, 13.0, 0.0).clicked() {
                uninstall = Some(meta.id.clone());
                *confirm = None;
            }
        });
        if clicked {
            activate = Some(Some(meta.id.clone()));
        }
    }
    if let Some(theme) = activate {
        ctx.act(Action::ActivateTheme(theme));
    }
    if let Some(id) = uninstall {
        if active.as_deref() == Some(id.as_str()) {
            ctx.act(Action::ActivateTheme(None));
        }
        let done = themes_state.lock().unwrap().manager.uninstall(&id);
        match done {
            Ok(()) => ctx.act(Action::ReloadThemes),
            Err(e) => ctx.toast(t!("Uninstall failed: {error}", error = e)),
        }
    }
    for (path, error) in &broken {
        s::setting(ui, &path.display().to_string(), &t!("Can't load: {error}", error = error), |_| {});
    }

    theme_options(ui, ctx, themes_state);

    s::group_title(ui, t!("Theme files"));
    if button(ui, t!("Install a theme"), t!("A theme is a .zip or .aurora-theme file."), t!("Install Theme…"))
        && let Some(file) = rfd::FileDialog::new().add_filter("Aurora Theme", &["zip", "aurora-theme"]).pick_file()
    {
        match themes::install_zip(&file, &dir) {
            Ok(meta) => {
                let mut st = themes_state.lock().unwrap();
                st.manager.note_theme_installed(&meta.id);
                st.manager.scan();
                ctx.act(Action::ActivateTheme(Some(meta.id)));
            }
            Err(e) => ctx.toast(t!("Install failed: {error}", error = e)),
        }
    }
    s::setting(ui, t!("Themes folder"), &dir.display().to_string(), |ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        if s::card_button(ui, t!("Open")).clicked() {
            let _ = std::fs::create_dir_all(&dir);
            local::open_folder(&dir);
        }
        if s::card_button(ui, t!("Reload")).clicked() {
            ctx.act(Action::ReloadThemes);
            ctx.toast(t!("Themes reloaded"));
        }
    });
    let mut reload = themes_state.lock().unwrap().hot_reload;
    if s::setting_switch(ui, t!("Reload the active theme when its files change"), "", &mut reload) {
        themes_state.lock().unwrap().hot_reload = reload;
    }
    if missing && button(ui, t!("Built-in themes"), t!("Some themes that come with Aurora were removed."), t!("Restore|themes")) {
        let done = themes_state.lock().unwrap().manager.restore_bundled_themes();
        match done {
            Ok(_) => ctx.act(Action::ReloadThemes),
            Err(e) => ctx.toast(t!("Restore failed: {error}", error = e)),
        }
    }
}

/// One theme, with its version and what it brings in `marks`. `more` adds what
/// can be done with it besides choosing it. True when it was chosen.
fn theme_row(ui: &mut Ui, name: &str, marks: &[&str], help: &str, active: bool, more: impl FnOnce(&mut Ui)) -> bool {
    let value: Vec<_> = marks.iter().copied().chain(active.then_some(t!("Active"))).filter(|mark| !mark.is_empty()).collect();
    s::setting_row(ui, name, &value.join(" · "), help, |ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        let chosen = !active && s::card_button(ui, t!("Activate")).clicked();
        more(ui);
        chosen
    })
}

/// What the active theme lets people change.
fn theme_options(ui: &mut Ui, ctx: &mut Ctx, themes_state: &crate::app::SharedThemeManager) {
    use themes::{OptionKind, OptionValue};
    let (id, options, values) = {
        let st = themes_state.lock().unwrap();
        let Some(theme) = st.manager.active_manifest().filter(|m| !m.options.is_empty()) else { return };
        (theme.meta.id.clone(), theme.options.clone(), st.manager.load_option_values(&theme.meta.id))
    };
    s::group_title(ui, t!("Theme options"));
    for (key, option) in &options {
        let now = values.get(key).unwrap_or(&option.default);
        let (label, help) = (option.label.as_str(), option.description.as_str());
        let picked = match option.kind {
            OptionKind::Bool => {
                let mut on = now.as_bool().unwrap_or(false);
                s::setting_switch(ui, label, help, &mut on).then(|| on.to_string())
            }
            OptionKind::Select => {
                let choices: Vec<_> = option.choices.iter().map(|c| (c.value.as_str(), c.label.as_str())).collect();
                let mut value = now.as_str().unwrap_or("");
                s::setting(ui, label, help, |ui| s::choose(ui, &mut value, &choices)).then(|| value.to_owned())
            }
            OptionKind::Color => {
                let was = now.as_str().and_then(|c| themes::parse_hex_color(c).ok()).unwrap_or(s::BLUE);
                let mut color = was;
                s::setting(ui, label, help, |ui| {
                    s::centered(ui, 42.0, |ui| {
                        ui.spacing_mut().item_spacing.x = 12.0;
                        ui.color_edit_button_srgba(&mut color);
                        let typed = s::input_of(ui, egui::Id::unique(("steam-theme-color", key)), &themes::color_to_hex(was), "", 110.0);
                        color = typed.and_then(|text| themes::parse_hex_color(&text).ok()).unwrap_or(color);
                    });
                });
                (color != was).then(|| themes::color_to_hex(color))
            }
            OptionKind::Slider => {
                let finite = |v: Option<f32>, or: f32| v.filter(|v| v.is_finite()).unwrap_or(or);
                let low = finite(option.min, 0.0);
                let high = finite(option.max, 100.0).max(low);
                let step = Some(finite(option.step, 0.0)).filter(|s| *s > 0.0).unwrap_or((high - low) / 100.0);
                let mut value = finite(now.as_f32(), low).clamp(low, high);
                let shown = OptionValue::Number(value as f64).to_string_value();
                let moved = s::setting_slider(ui, label, help, &shown, &mut value, low..=high, step, None, None).changed();
                moved.then(|| OptionValue::Number(value as f64).to_string_value())
            }
        };
        if let Some(value) = picked {
            ctx.act(Action::SetThemeOption { theme_id: id.clone(), key: key.clone(), value });
        }
    }
    if button(ui, t!("Reset the options of this theme"), "", t!("Reset")) {
        let mut st = themes_state.lock().unwrap();
        match st.manager.reset_options(&id) {
            Ok(()) => {
                st.revision = st.revision.wrapping_add(1);
                st.dirty = true;
            }
            Err(e) => ctx.toast(t!("Reset failed: {error}", error = e)),
        }
    }
}

// ---------- about ----------

fn about(ui: &mut Ui) {
    s::setting(ui, &format!("Aurora {}", env!("CARGO_PKG_VERSION")), t!("A native Steam client written in Rust."), |_| {});
    crate::updater::steam_settings(ui);
    let dir = client::store::config_dir();
    if button(ui, t!("Data folder"), &dir.display().to_string(), t!("Open")) {
        let _ = std::fs::create_dir_all(&dir);
        local::open_folder(&dir);
    }
    if button(ui, t!("System Information"), "", t!("View|steam")) {
        system_info::open(ui.ctx(), system_info::Page::System);
    }
    if button(ui, t!("System Report"), t!("The same with the last crash and the end of the log."), t!("View|steam")) {
        system_info::open(ui.ctx(), system_info::Page::Report);
    }
    s::group_title(ui, t!("Legal|store"));
    for (name, url) in crate::steam::menus::legal() {
        if button(ui, name, "", t!("Open")) {
            web(url);
        }
    }
    ui.add_space(12.0);
    s::note(ui, t!("Not affiliated with Valve. Steam is a trademark of Valve Corporation."));
    s::note(ui, t!("Fonts: Noto Sans, Geist and Inter (OFL). Icons: Phosphor (MIT). Protocol definitions: SteamTracking/Protobufs."));
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Event, Shape};

    fn names() -> Vec<&'static str> {
        entries().iter().map(|e| if let Entry::Page(_, name, _) = e { name } else { "-" }).collect()
    }

    #[test]
    fn the_list_has_the_order_of_steam_and_then_aurora_own_pages() {
        let steam = "Account, Friends & Chat, Family, Security, -, Notifications, Interface, Store, Library, Downloads, Storage, Cloud, In Game";
        let compatibility = if cfg!(windows) { "" } else { ", Compatibility" };
        assert_eq!(names().join(", "), format!("{steam}{compatibility}, Accessibility, -, Controller, Voice, Remote Play, Music, -, Appearance, Plugins, About"));
    }

    /// The settings in a window, and what they work with.
    struct Stage {
        egui: egui::Context,
        theme: Theme,
        registry: extensions::Registry,
        settings: Settings,
        client: client::Client,
        state: client::State,
        local: local::LocalState,
        size: egui::Vec2,
        time: f64,
        _rt: tokio::runtime::Runtime,
    }

    impl Stage {
        fn new(downloads: &str) -> Self {
            let rt = tokio::runtime::Runtime::new().unwrap();
            let egui = egui::Context::default();
            egui_extras::install_image_loaders(&egui);
            ui::install_fonts(&egui);
            let theme = Theme { widget_style: ui::WidgetStyle::Steam, ..Theme::nevko() };
            theme.apply(&egui);
            let none = std::path::PathBuf::from("/nonexistent/aurora");
            let manager = themes::ThemeManager::new(none.clone(), none);
            let themes = std::sync::Arc::new(std::sync::Mutex::new(crate::app::ThemeState { manager, hot_reload: false, last_error: None, dirty: false, revision: 0 }));
            let flags = SharedFlags::default();
            let mut registry = extensions::Registry::default();
            registry.register(crate::builtin::store::Store::new(rt.handle().clone(), egui.clone()));
            registry.register(crate::builtin::library::Library::default());
            registry.register(crate::builtin::downloads::Downloads::new(flags.clone()));
            registry.load("downloads", downloads);
            let mut settings = Settings::new(flags, themes);
            // Not the answer of this computer, and no program started to get it.
            settings.handler = Some(false);
            let client = client::Client::from_sender(tokio::sync::mpsc::unbounded_channel().0);
            let (me, friend) = (model::account_to_steam_id(1), model::account_to_steam_id(2));
            let member = |steam_id, role| model::FamilyMember { steam_id, role, joined: 1_710_000_000, cooldown: 0 };
            let family = model::Family {
                id: 1,
                name: "Demo family".into(),
                members: vec![member(me, model::FamilyRole::Adult), member(friend, model::FamilyRole::Child)],
                free_spots: 3,
                ..Default::default()
            };
            let state = client::State {
                steam_id: me,
                account: "demo_account".into(),
                persona_name: "Demo".into(),
                country: "FR".into(),
                email: Some(("someone.with.a.name@example.com".into(), false)),
                family: Some(Ok(model::FamilyStatus { family: Some(family), role: model::FamilyRole::Adult, ..Default::default() })),
                notify_prefs: Some(model::NotifyPrefs([6, 5, 3, 4, 2, 9, 11, 12, 28, 8, 16, 17, 15, 18].map(|kind| (kind, 11)).into())),
                email_opt_out: Some(Ok(Default::default())),
                devices: Some(Ok(vec![model::SignedInDevice { name: "The computer with a long name in the living room".into(), this: true, last_seen: Some(model::DeviceUse { time: 1_766_700_000, place: "Saint-Germain-en-Laye, Île-de-France, FR".into() }), ..Default::default() }])),
                ..Default::default()
            };
            Self { egui, theme, registry, settings, client, state, local: Default::default(), size: vec2(850.0, 3000.0), time: 0.0, _rt: rt }
        }

        /// `count` installed games in a folder of this computer.
        fn install(&mut self, count: u32) {
            let library = std::env::temp_dir();
            self.local.libraries = vec![library.clone()];
            self.local.games = (1..=count).map(|app_id| model::InstalledGame {
                app_id,
                name: format!("The Game With a Long Name: Complete Edition {app_id}"),
                install_dir: library.clone(),
                library: library.clone(),
                size_on_disk: 53_687_091_200,
                last_updated: None,
                last_update_bytes: None,
                last_played: Some(1_766_700_000),
                playtime_minutes: None,
                state: model::InstallState::Installed,
            }).collect();
        }

        fn frame(&mut self, events: Vec<Event>) -> Vec<egui::epaint::ClippedShape> {
            self.time += 0.5;
            let screen = Rect::from_min_size(pos2(0.0, 0.0), self.size);
            let viewports = std::iter::once((window::window_id(), Default::default())).collect();
            let input = egui::RawInput { viewport_id: window::window_id(), viewports, screen_rect: Some(screen), time: Some(self.time), events, ..Default::default() };
            let mut out = self.egui.run_ui(input, |ui| {
                let mut actions = Vec::new();
                let mut ctx = Ctx::new(&self.state, &self.local, &self.theme, 1.0, &self.client, &mut self.registry, &mut actions);
                self.settings.steam_page(ui, &self.theme, &mut ctx);
            });
            out.textures_delta.clear();
            out.shapes
        }

        /// Opens a page. It has slid in by the second frame.
        fn show(&mut self, section: Section) -> Vec<egui::epaint::ClippedShape> {
            self.settings.section = section;
            self.frame(vec![]);
            self.frame(vec![])
        }

        fn click(&mut self, at: egui::Pos2) {
            self.frame(vec![Event::PointerMoved(at)]);
            for pressed in [true, false] {
                self.frame(vec![Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() }]);
            }
        }
    }

    /// Where a text stands.
    fn find(shapes: &[egui::epaint::ClippedShape], text: &str) -> Rect {
        window::texts(shapes).into_iter().find(|t| t.0 == text).unwrap_or_else(|| panic!("no {text}")).1
    }

    /// Draws every page in the smallest window: nothing may stick out of its
    /// card at the right, and the cards keep Steam's places. In the narrower
    /// windows, which a larger scale or a tiling window manager leaves, no text
    /// lies over another. Only in English: the language belongs to the whole
    /// process and other tests read it.
    #[test]
    fn every_page_fits_into_the_smallest_window() {
        let mut stage = Stage::new(r#"{"region":"auto","limit_bandwidth":true,"schedule":true}"#);
        stage.install(3);
        for width in [850.0f32, 680.0, 567.0, 531.0] {
            stage.size.x = width;
            for entry in entries() {
                // The controllers would start the driver of this computer.
                let Entry::Page(section, name, _) = entry else { continue };
                if section == Section::Controller {
                    continue;
                }
                let mut texts: Vec<(Rect, String)> = Vec::new();
                for shape in stage.show(section) {
                    match &shape.shape {
                        Shape::Rect(r) if width == 850.0 && r.fill == s::CARD && r.rect.left() == 222.0 => assert_eq!(r.rect.right(), 824.0, "{name}"),
                        Shape::Text(text) if !text.galley.text().trim().is_empty() => {
                            let place = text.visual_bounding_rect().intersect(shape.clip_rect);
                            let text = text.galley.text();
                            assert!(place.right() <= width - 25.5, "{name} at {width}: {text:?} ends at {}", place.right());
                            for (other, its) in &texts {
                                let both = place.intersect(*other);
                                assert!(both.width() <= 2.0 || both.height() <= 3.0, "{name} at {width}: {text:?} and {its:?} lie over each other");
                            }
                            texts.push((place, text.to_owned()));
                        }
                        _ => {}
                    }
                }
            }
        }
    }

    #[test]
    fn the_keys_of_the_overlay_can_be_changed_and_put_back() {
        let mut stage = Stage::new("");
        let usual = OverlayKeys::default();
        assert!(!window::texts(&stage.show(Section::Overlay)).iter().any(|t| t.0 == "Reset"));
        let shot = find(&stage.show(Section::Overlay), "F12").center();
        stage.click(shot);
        stage.frame(vec![]);
        let ctrl = egui::Modifiers { ctrl: true, command: true, ..Default::default() };
        stage.frame(vec![Event::Key { key: egui::Key::P, physical_key: None, pressed: true, repeat: false, modifiers: ctrl }]);
        let confirm = find(&stage.frame(vec![]), "Confirm").center();
        stage.click(confirm);
        let keys = stage.settings.flags.lock().unwrap().overlay_keys;
        assert_eq!((keys.overlay, keys.screenshot.label()), (usual.overlay, "Ctrl+P".to_owned()));
        let reset = find(&stage.frame(vec![]), "Reset").center();
        stage.click(reset);
        assert_eq!(stage.settings.flags.lock().unwrap().overlay_keys, usual);
    }

    #[test]
    fn a_typed_limit_counts_when_another_page_is_opened() {
        let mut stage = Stage::new(r#"{"region":"auto","limit_bandwidth":true,"limit_kbps":5000}"#);
        let field = find(&stage.show(Section::Downloads), "5000").center();
        stage.click(field);
        let all = egui::Modifiers { ctrl: true, command: true, ..Default::default() };
        stage.frame(vec![Event::Key { key: egui::Key::A, physical_key: None, pressed: true, repeat: false, modifiers: all }]);
        let shown = stage.frame(vec![Event::Text("700".into())]);
        let account = find(&shown, "Account").center();
        find(&shown, "700");
        stage.click(account);
        assert!(stage.settings.section == Section::Account);
        let saved = stage.registry.save_all().into_iter().find(|s| s.0 == "downloads").unwrap().1;
        assert!(saved.contains(r#""limit_kbps":700,"#), "{saved}");
        // What cannot be a limit is corrected on the page once the field is left.
        let field = find(&stage.show(Section::Downloads), "700").center();
        stage.click(field);
        assert!(!window::texts(&stage.frame(vec![Event::Text("999".into())])).iter().any(|t| t.0 == "700"));
        stage.click(pos2(500.0, 2900.0));
        find(&stage.frame(vec![]), "700");
    }

    #[test]
    fn a_click_on_the_current_entry_leads_back_to_its_first_page() {
        let mut stage = Stage::new("");
        stage.settings.acct.open(AccountView::Details);
        let entry = find(&stage.show(Section::Account), "Account").center();
        stage.click(entry);
        assert!(stage.settings.acct.view == AccountView::Home);
    }

    /// Counts the pictures that are asked for, and has none.
    #[derive(Default)]
    struct Pictures(std::sync::Mutex<std::collections::BTreeSet<String>>);

    impl egui::load::BytesLoader for Pictures {
        fn id(&self) -> &str {
            "test-pictures"
        }
        fn load(&self, _: &egui::Context, uri: &str) -> egui::load::BytesLoadResult {
            if !uri.starts_with("http") {
                return Err(egui::load::LoadError::NotSupported);
            }
            self.0.lock().unwrap().insert(uri.to_owned());
            Ok(egui::load::BytesPoll::Pending { size: None })
        }
        fn forget(&self, _: &str) {}
        fn forget_all(&self) {}
        fn byte_size(&self) -> usize {
            0
        }
    }

    #[test]
    fn the_storage_page_draws_the_games_in_sight_and_keeps_its_buttons() {
        let mut stage = Stage::new("");
        let pictures = std::sync::Arc::new(Pictures::default());
        stage.egui.add_bytes_loader(pictures.clone());
        stage.size.y = 722.0;
        stage.install(2000);
        let shapes = stage.show(Section::Folders);
        let asked = pictures.0.lock().unwrap().len();
        assert!((5..12).contains(&asked), "{asked} pictures");
        let (items, uninstall) = (find(&shapes, "Items"), find(&shapes, "Uninstall"));
        assert!((uninstall.center().y - (722.0 - 26.0 - 17.0)).abs() <= 2.0);
        // Only the games scroll.
        let wheel = Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: vec2(0.0, -5000.0), phase: egui::TouchPhase::Move, source: egui::MouseWheelSource::Trackpad, modifiers: Default::default() };
        stage.frame(vec![Event::PointerMoved(pos2(500.0, 400.0)), wheel]);
        let shapes = stage.frame(vec![]);
        assert_eq!((find(&shapes, "Items"), find(&shapes, "Uninstall")), (items, uninstall));
        assert!(!window::texts(&shapes).iter().any(|t| t.0.ends_with("Edition 2000")), "the first game has gone");
        // The whole row is the check box.
        stage.click(pos2(500.0, 400.0));
        assert!(window::texts(&stage.frame(vec![])).iter().any(|t| t.0 == "SELECTED 1 APP (50 GB)"));
    }

    #[test]
    fn another_drive_of_the_list_shows_its_games() {
        let mut stage = Stage::new("");
        stage.install(3);
        let other = std::env::current_dir().unwrap();
        stage.local.libraries.push(other.clone());
        stage.local.games[2].library = other.clone();
        let name = crate::builtin::storage_ui::folder_name(&stage.local.steam_root, &other, &stage.local.libraries);
        stage.show(Section::Folders);
        stage.click(pos2(400.0, 98.0));
        let shapes = stage.frame(vec![]);
        let row = window::texts(&shapes).into_iter().find(|t| t.0.starts_with(&format!("{}    ", name))).expect("the row of the other folder").1;
        stage.click(row.center());
        let texts = window::texts(&stage.frame(vec![]));
        assert!(texts.iter().any(|t| t.0.ends_with("Edition 3")) && !texts.iter().any(|t| t.0.ends_with("Edition 1")), "{texts:?}");
    }
}
