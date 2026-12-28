//! The interface of the Steam desktop client. It is drawn when the active
//! theme sets `widget_style = "steam"`; every other theme keeps Aurora's own.
//!
//! A drawing function that has a version here hands over in its first lines:
//! `if ui::steam(t) && self.steam_home(ui, t, ctx) { return; }`. The new
//! function returns `false` as long as it draws nothing, and the old one goes
//! on. A new function must therefore never call the old one it stands for.
//!
//! The controls are in `ui::steam_style`. A view that needs the private state
//! of a built-in page is a child module of that page and is declared there:
//! `library.rs` with `library_*.rs`, `properties.rs`, `downloads.rs`,
//! `settings_pages.rs` with the pages beside it, `storage.rs` and `update.rs`.
//! The others are declared below.

use crate::app::SteamApp;
use extensions::Action;
use i18n::t;

pub mod chat;
pub mod chat_report;
pub mod cover;
pub mod effects;
pub mod friends;
mod friends_card;
mod friends_dialogs;
mod friends_menu;
pub mod game_invite;
pub mod glyphs;
pub mod group_dialogs;
pub mod group_settings;
pub mod launch;
pub mod launch_choice;
pub mod login;
pub mod market;
pub mod menus;
pub mod music;
pub mod notifications;
pub mod picker;
pub mod settings_window;
pub mod shell;
pub mod small_mode;
pub mod web_page;
pub mod web_parts;
pub mod system_info;
pub mod voice;
pub mod voice_web;
pub mod web_style;

/// What the views remember between frames, one structure per file.
/// It is the field `steam` of [`SteamApp`].
#[derive(Default)]
#[allow(dead_code)] // each view reads its own part once it is written
pub struct State {
    pub shell: shell::State,
    pub menus: menus::State,
    pub notifications: notifications::State,
    pub settings: settings_window::State,
    pub friends: friends::State,
    pub chat: chat::State,
    pub group_settings: group_settings::State,
    pub login: login::State,
    pub launch: launch::State,
    /// Games that start once one of their launch entries is chosen.
    pub launch_choices: std::collections::VecDeque<launch_choice::Waiting>,
    pub small_mode: small_mode::State,
    pub voice: voice::State,
    pub screenshots: crate::builtin::screenshots::steam::Window,
}

/// A time of the day in seconds: "2:44", in English "2:44 AM".
pub fn clock(time: u64) -> String {
    let (h, m) = (time / 3600 % 24, time / 60 % 60);
    if i18n::language() == i18n::Lang::English {
        format!("{}:{m:02} {}", if h % 12 == 0 { 12 } else { h % 12 }, if h < 12 { "AM" } else { "PM" })
    } else {
        format!("{h}:{m:02}")
    }
}

/// How long ago something was, in Steam's words and steps: "1 day and 3 hours ago".
pub fn ago(seconds: u64) -> String {
    const HOUR: u64 = 3600;
    const DAY: u64 = 24 * HOUR;
    const WEEK: u64 = 7 * DAY;
    // A twelfth of a year of 365 days.
    const MONTH: u64 = 2_628_000;
    const YEAR: u64 = 365 * DAY;
    let s = seconds;
    match s {
        0..60 => t!("less than a minute ago").into(),
        60..120 => t!("1 minute ago").into(),
        120..HOUR => t!("{n} minutes ago", n = s / 60),
        HOUR..7200 => match (s - HOUR) / 60 {
            0 | 1 => t!("1 hour ago").into(),
            n => t!("1 hour and {n} minutes ago", n = n),
        },
        7200..DAY => t!("{n} hours ago", n = s / HOUR),
        _ if s < 2 * DAY => match (s - DAY) / HOUR {
            0 | 1 => t!("1 day ago").into(),
            n => t!("1 day and {n} hours ago", n = n),
        },
        _ if s < WEEK => t!("{n} days ago", n = s / DAY),
        _ if s < 2 * WEEK => t!("1 week ago").into(),
        _ if s < 2 * MONTH => t!("{n} weeks ago", n = s / WEEK),
        _ if s < YEAR => t!("{n} months ago", n = s / MONTH),
        _ if s < 2 * YEAR => match (s - YEAR) / MONTH {
            0 | 1 => t!("1 year ago").into(),
            n => t!("1 year and {n} months ago", n = n),
        },
        _ => t!("{n} years ago", n = s / YEAR),
    }
}

/// The views that have a window of their own, and the questions that can come
/// up over every page. Called on every frame, also while the main window is
/// hidden in the tray.
pub fn windows(app: &mut SteamApp, ctx: &egui::Context, actions: &mut Vec<Action>) {
    voice::follow(app, ctx);
    let steam = ui::steam(&app.prefs.theme);
    if steam {
        voice::questions(app, ctx);
        if group_dialogs::to_settings(ctx) {
            actions.push(Action::Navigate { page: "settings".into(), arg: Some("notifications".into()) });
        }
        settings_window::show(app, ctx, actions);
        group_settings::show(app, ctx, actions);
        crate::builtin::screenshots::steam::show(app, ctx, actions);
        system_info::show(app, ctx);
        menus::leaving(app, ctx);
        friends::open_asked(app, ctx);
    } else if std::mem::take(&mut app.steam.settings.open) {
        // Another theme was chosen in the window: the settings go on as a page.
        actions.push(Action::Navigate { page: "settings".into(), arg: None });
    } else {
        // The page of the other themes shows them.
        app.steam.screenshots.open = false;
    }
    let shown = steam && app.steam.settings.open && !app.bigpicture.active || app.overlay.shows_page("settings");
    if app.steam.settings.went(shown) {
        // The microphone test does not outlive its page. Without one this does nothing.
        app.client.send(client::Command::Voice(model::voice::VoiceOp::MicTest(model::voice::MicTestOp::Cancel)));
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_time_goes_by_in_steams_steps() {
        const DAY: u64 = 86_400;
        let steps = [
            (59, "less than a minute ago"), (119, "1 minute ago"), (3_599, "59 minutes ago"), (3_600 + 119, "1 hour ago"), (3_600 + 120, "1 hour and 2 minutes ago"),
            (7_200, "2 hours ago"), (DAY + 7_199, "1 day ago"), (DAY + 7_200, "1 day and 2 hours ago"), (6 * DAY, "6 days ago"), (13 * DAY, "1 week ago"),
            (60 * DAY, "8 weeks ago"), (61 * DAY, "2 months ago"), (365 * DAY, "1 year ago"), (430 * DAY, "1 year and 2 months ago"), (800 * DAY, "2 years ago"),
        ];
        for (seconds, words) in steps {
            assert_eq!(super::ago(seconds), words);
        }
    }
}
