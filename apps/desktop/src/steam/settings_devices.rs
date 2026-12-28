//! The group "Authorized devices" of the page "Security": the computers, phones
//! and browsers that are signed in to the account, and the question before one
//! of them is signed out. Steam has this list on its website only.

use super::*;
use model::{DeviceKind, DeviceUse, SignedInDevice, SteamId};

const WEBSITE: &str = "https://store.steampowered.com/account/authorizeddevices";

/// What this group remembers between frames.
#[derive(Default)]
pub(super) struct State {
    /// The account that all of this is about.
    account: SteamId,
    /// Its devices were asked for.
    asked: bool,
    /// The device that the open question is about.
    question: Option<SignedInDevice>,
    /// The list was asked for and has not come yet.
    loading: bool,
    /// Steam has not answered yet about these.
    leaving: Vec<SignedInDevice>,
    /// Those that Steam did not sign out, and why.
    refused: Vec<(SignedInDevice, String)>,
}

impl State {
    /// Nothing that was asked for one account counts for the next one.
    fn belongs_to(&mut self, account: SteamId) {
        if self.account != account {
            *self = Self { account, ..Default::default() };
        }
    }

    /// Another page is open: the next visit asks for the list again.
    pub(super) fn left(&mut self) {
        (self.asked, self.question) = (false, None);
        self.refused.clear();
    }

    pub(super) fn on_event(&mut self, event: &client::Event, ctx: &mut Ctx) {
        self.belongs_to(ctx.state.steam_id);
        if let client::Event::Devices(_) = event {
            self.loading = false;
        }
        let client::Event::DeviceSignedOut { id, result } = event else { return };
        let Some(at) = self.leaving.iter().position(|d| d.id == *id) else { return };
        let device = self.leaving.remove(at);
        match result {
            Err(e) => self.refused.push((device, e.clone())),
            // Steam does not take the saved sign-in of this computer any more.
            Ok(()) if device.this => {
                ctx.send(Command::ForgetAccount { account: ctx.state.account.clone() });
                ctx.send(Command::LogOut);
            }
            Ok(()) => ctx.toast(t!("{name} is signed out", name = name(&device))),
        }
    }
}

fn name(device: &SignedInDevice) -> &str {
    if device.name.is_empty() { t!("Unnamed device") } else { &device.name }
}

/// "Steam client", then a line each for the last and the first use.
fn about(device: &SignedInDevice) -> String {
    let kind = match device.kind {
        DeviceKind::Client => t!("Steam client"),
        DeviceKind::Browser => t!("Web Browser|steam"),
        DeviceKind::Mobile => t!("Steam Mobile app"),
        DeviceKind::Unknown => "",
    };
    let used = |u: &DeviceUse| if u.place.is_empty() { ui::date(u.time) } else { format!("{} · {}", ui::date(u.time), u.place) };
    let last = device.last_seen.as_ref().map(|u| t!("Last used: {when}", when = used(u)));
    let first = device.first_seen.as_ref().map(|u| t!("Signed in: {when}", when = used(u)));
    [Some(kind.to_owned()).filter(|k| !k.is_empty()), last, first].into_iter().flatten().collect::<Vec<_>>().join("\n")
}

pub(super) fn show(ui: &mut Ui, ctx: &mut Ctx, page: &mut State) {
    page.belongs_to(ctx.state.steam_id);
    let online = ctx.state.link == client::Link::Online;
    if online && !page.asked {
        (page.asked, page.loading) = (true, true);
        ctx.send(Command::LoadDevices);
    }
    s::group_title(ui, t!("Authorized devices"));
    for (device, error) in &page.refused {
        s::note(ui, &t!("Steam did not sign out {name}: {error}. You can do it on Steam's website.", name = name(device), error = i18n::tr_dyn(error)));
    }
    match &ctx.state.devices {
        Some(Ok(devices)) => {
            for device in devices {
                let mark = if device.this { t!("This computer") } else { "" };
                let busy = page.leaving.iter().any(|d| d.id == device.id);
                let clicked = s::setting_row(ui, name(device), mark, &about(device), |ui| {
                    ui.add_enabled_ui(online && !busy, |ui| ui.push_id(device.id, |ui| s::card_button(ui, t!("Sign Out")).clicked()).inner).inner
                });
                if clicked {
                    page.question = Some(device.clone());
                }
            }
        }
        Some(Err(e)) if !page.loading => {
            if button(ui, t!("Steam did not send the list of your devices"), &i18n::tr_dyn(e), t!("Retry")) {
                page.asked = false;
            }
        }
        _ if online => s::note(ui, t!("Loading…")),
        _ => {}
    }
    if button(ui, t!("On Steam's website"), t!("See and remove devices signed in to your account"), t!("Manage devices")) {
        web(WEBSITE);
    }
    let Some(device) = &page.question else { return };
    // Steam names the sign-in that asks. Without that, any of them can be this computer.
    let known = device.this || matches!(&ctx.state.devices, Some(Ok(list)) if list.iter().any(|d| d.this));
    let modal = w::modal(ui.ctx(), egui::Id::unique("steam-device-question")).show(ui.ctx(), |ui| question(ui, device, known));
    match modal.inner {
        Some(true) => {
            if let Some(device) = page.question.take() {
                page.refused.retain(|r| r.0.id != device.id);
                ctx.send(Command::SignOutDevice { id: device.id });
                page.leaving.push(device);
            }
        }
        Some(false) => page.question = None,
        None if modal.should_close() => page.question = None,
        None => {}
    }
}

/// `known`: Steam said which device is this computer. `Some`: answered.
fn question(ui: &mut Ui, device: &SignedInDevice, known: bool) -> Option<bool> {
    ui.set_width(s::dialog_width(ui.ctx(), 480.0));
    ui.spacing_mut().item_spacing.y = 8.0;
    s::dialog_body(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 8.0;
        s::dialog_title(ui, &t!("Sign out {name}?", name = name(device)), true);
        if device.this {
            s::dialog_warning(ui, t!("This is the computer you are using now."));
            s::dialog_text(ui, t!("Aurora will sign out and forget the saved sign-in. You will need your account name, password and Steam Guard to come back."));
            return;
        }
        s::dialog_text(ui, &about(device));
        s::dialog_text(ui, t!("Whoever uses this device will need your account name, password and Steam Guard to sign in again."));
        if !known {
            s::dialog_warning(ui, t!("Steam did not say which of the devices is this computer. If it is this one, Aurora will be signed out too."));
        }
    });
    let buttons = [(t!("Sign Out"), s::Look::Red, true), (t!("Cancel"), s::Look::Grey, true)];
    s::dialog_choice(ui, &buttons, Some(1)).map(|i| i == 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::steam::settings_window::{painted, with_ctx};

    fn device(id: u64, this: bool) -> SignedInDevice {
        let last_seen = Some(DeviceUse { time: 1_766_700_000, place: "Lyon, FR".into() });
        SignedInDevice { id, name: "Office".into(), kind: DeviceKind::Client, this, last_seen, ..Default::default() }
    }

    #[test]
    fn a_device_has_its_kind_place_and_date() {
        let text = about(&device(1, false));
        assert_eq!(text, format!("Steam client\nLast used: {} · Lyon, FR", ui::date(1_766_700_000)));
        assert_eq!(about(&SignedInDevice::default()), "");
        assert_eq!(name(&SignedInDevice::default()), "Unnamed device");
    }

    #[test]
    fn the_question_says_when_it_is_this_computer() {
        let asked = |device: &SignedInDevice, known| painted(|ui| _ = question(ui, device, known)).0.join(" | ");
        let now = "This is the computer you are using now.";
        assert!(asked(&device(1, true), true).contains(now));
        let other = asked(&device(1, false), true);
        assert!(!other.contains(now) && !other.contains("did not say") && other.contains("Lyon, FR"), "{other}");
        assert!(asked(&device(1, false), false).contains("did not say which"));
    }

    /// The group with a mouse, and the commands that it sends.
    struct Stage {
        egui: egui::Context,
        page: State,
        state: client::State,
        client: client::Client,
        sent: tokio::sync::mpsc::UnboundedReceiver<Command>,
        time: f64,
    }

    impl Stage {
        fn new(devices: Result<Vec<SignedInDevice>, String>) -> Self {
            let (sender, sent) = tokio::sync::mpsc::unbounded_channel();
            let egui = egui::Context::default();
            ui::install_fonts(&egui);
            let state = client::State { link: client::Link::Online, steam_id: 1, account: "demo".into(), devices: Some(devices), ..Default::default() };
            let mut stage = Self { egui, page: State::default(), state, client: client::Client::from_sender(sender), sent, time: 0.0 };
            stage.frame(vec![]);
            stage.event(client::Event::Devices(stage.state.devices.clone().unwrap()));
            stage.sent();
            stage
        }

        fn with<R>(&mut self, add: impl FnOnce(&mut Ctx, &mut State) -> R) -> R {
            let (local, theme) = (local::LocalState::default(), Theme { widget_style: ui::WidgetStyle::Steam, ..Theme::nevko() });
            let (mut registry, mut actions) = (extensions::Registry::default(), Vec::new());
            add(&mut Ctx::new(&self.state, &local, &theme, 1.0, &self.client, &mut registry, &mut actions), &mut self.page)
        }

        fn frame(&mut self, events: Vec<egui::Event>) -> Vec<(String, egui::Rect)> {
            self.time += 0.2;
            let screen_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(650.0, 700.0)));
            let input = egui::RawInput { screen_rect, time: Some(self.time), events, ..Default::default() };
            let egui = self.egui.clone();
            let mut out = self.with(|ctx, page| egui.run_ui(input, |ui| show(ui, ctx, page)));
            out.textures_delta.clear();
            crate::steam::settings_window::texts(&out.shapes)
        }

        fn shows(&mut self, text: &str) -> bool {
            self.frame(vec![]).iter().any(|t| t.0.contains(text))
        }

        /// Clicks on the `nth` place that says `text`, or on the last one.
        fn click(&mut self, text: &str, nth: Option<usize>) {
            let places: Vec<_> = self.frame(vec![]).into_iter().filter(|t| t.0 == text).map(|t| t.1.center()).collect();
            let pos = places[nth.unwrap_or(places.len() - 1)];
            let button = |pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
            for events in [vec![egui::Event::PointerMoved(pos)], vec![button(true)], vec![button(false)], vec![]] {
                self.frame(events);
            }
        }

        fn sign_out(&mut self, nth: usize) {
            self.click("Sign Out", Some(nth));
            self.click("Sign Out", None);
        }

        fn event(&mut self, event: client::Event) {
            self.state.apply(&event);
            self.with(|ctx, page| page.on_event(&event, ctx));
        }

        fn answer(&mut self, id: u64, result: Result<(), &str>) {
            self.event(client::Event::DeviceSignedOut { id, result: result.map_err(String::from) });
        }

        fn sent(&mut self) -> Vec<String> {
            std::iter::from_fn(|| self.sent.try_recv().ok()).map(|command| format!("{command:?}")).collect()
        }
    }

    fn three() -> Stage {
        let named = |id, name: &str, this| SignedInDevice { name: name.into(), ..device(id, this) };
        Stage::new(Ok(vec![named(1, "Desk", true), named(2, "Phone", false), named(3, "Tablet", false)]))
    }

    #[test]
    fn each_of_two_answers_counts() {
        let mut stage = three();
        stage.sign_out(1);
        stage.sign_out(2);
        assert_eq!(stage.sent().len(), 2);
        // A click on the button of the first one does nothing while it waits.
        stage.click("Sign Out", Some(1));
        assert!(!stage.shows("Sign out Phone?"));
        stage.answer(8, Ok(()));
        stage.answer(2, Err("Access denied"));
        stage.answer(3, Err("Timeout"));
        assert!(stage.shows("did not sign out Phone: Access denied") && stage.shows("did not sign out Tablet: Timeout"));
        // Another try takes only its own line away.
        stage.sign_out(1);
        assert!(!stage.shows("did not sign out Phone") && stage.shows("did not sign out Tablet"));
    }

    #[test]
    fn this_computer_is_forgotten_also_when_another_was_signed_out_after_it() {
        let mut stage = three();
        stage.sign_out(0);
        stage.sign_out(1);
        stage.sent();
        stage.answer(1, Ok(()));
        stage.answer(2, Ok(()));
        let sent = stage.sent().join(" ");
        assert!(sent.contains("ForgetAccount") && sent.contains("LogOut"), "{sent}");
    }

    #[test]
    fn an_answer_for_the_account_before_does_not_sign_out_the_next_one() {
        let mut stage = three();
        stage.sign_out(0);
        stage.sent();
        stage.event(client::Event::LoggedIn { steam_id: 2, account: "other".into() });
        stage.answer(1, Ok(()));
        assert!(stage.sent().is_empty());
    }

    #[test]
    fn a_retry_shows_that_it_waits() {
        let mut stage = Stage::new(Err("Timeout".into()));
        stage.click("Retry", None);
        assert!(stage.shows("Loading…") && !stage.shows("Retry"));
        assert_eq!(stage.sent().len(), 1);
        stage.event(client::Event::Devices(Err("Timeout".into())));
        assert!(stage.shows("Retry") && !stage.shows("Loading…"));
    }
}
