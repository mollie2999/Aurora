//! Signing in: name and password, QR code, codes, the account chooser and the
//! splash while a saved account signs in. One window of 700 x 440 for all of
//! it. Sizes and colors were read in the css of the Steam client.

use super::{cover, glyphs, shell};
use crate::app::SteamApp;
use crate::login::{self, LoginField};
use client::{Command, Guard, SavedAccount, state::Phase};
use egui::{Align, Color32, CornerRadius, FontId, Id, Key, Pos2, Rangef, Rect, Response, Role, Sense, Stroke, StrokeKind, Ui, UiBuilder, Vec2, WidgetInfo, pos2, vec2};
use i18n::t;
use model::{AppId, art};
use ui::Theme;
use ui::steam_style::{self as s, hex};
use ui::widgets::{self as w, EditMenu};

/// The window, and the same with the keyboard for touch screens under it.
pub const SIZE: [f32; 2] = [700.0, 440.0];
pub const TALL: [f32; 2] = [700.0, 690.0];

const BLUE: Color32 = hex(0x1999ff);
const TEXT: Color32 = hex(0xafafaf);
const WRONG: Color32 = hex(0xc15755);
const FIELD: Color32 = hex(0x32353c);
const FIELD_LIT: Color32 = hex(0x393c44);
const ROUND: CornerRadius = CornerRadius::same(2);
/// Space at the sides, and the width of the column with the QR code.
const SIDE: f32 = 41.0;
const QR: f32 = 200.0;
/// The pictures drift this many seconds in one direction, then back.
const DRIFT: f64 = 60.0;

/// What this view remembers between frames.
#[derive(Default)]
pub struct State {
    /// A code is typed although the app on the phone could confirm the sign-in.
    code: bool,
    /// A code is on its way to Steam.
    sent: bool,
}

/// The whole sign-in window, in place of `login::show`.
pub fn show(app: &mut SteamApp, ui: &mut Ui) -> bool {
    login::ask_qr(app);
    let t = app.prefs.theme.clone();
    let window = ui.max_rect();
    let games: Vec<AppId> = app.local.games.iter().map(|g| g.app_id).collect();
    ground(ui, window, &games);
    crate::chrome::drag_area(ui, window.with_max_y(window.top() + 30.0), false);

    let phase = app.state.phase.clone();
    let splash = login::wants_splash(app) && app.ask_language.is_none();
    let mut back = None;
    // The window without its line at the edge.
    let room = window.shrink(1.0);
    match &phase {
        _ if app.ask_language.is_some() => language(app, ui, &t, room),
        Phase::Guard(guards) => {
            back = Some(login::cancel as fn(&mut SteamApp));
            guard(app, ui, room, guards);
        }
        _ if app.login.connection_error.is_some() => {
            back = Some(crate::offline_ui::give_up);
            connection_error(app, ui, room);
        }
        _ if splash => signing_in(app, ui, room),
        _ if !login::shows_form(app) => accounts(app, ui, room),
        _ => {
            back = (!app.saved.is_empty()).then_some(login::to_saved);
            form(app, ui, room, &phase);
        }
    }
    if !matches!(phase, Phase::Guard(_)) {
        app.steam.login = State::default();
    }
    if !splash {
        if brand(ui, room, back.is_some()) && let Some(back) = back {
            back(app);
        }
        s::line(ui.painter(), pos2(window.center().x, window.top() + SIZE[1] - 12.0), Align::Center, t!("Not affiliated with Valve."), w::font(11.0), s::TEXT_DEAD);
        if login::wants_tall_window(app) {
            keyboard(app, ui, &t, window, matches!(phase, Phase::Guard(_)));
        }
    }

    if !crate::chrome::system_frame(ui.ctx()) {
        // Without a touch screen the keyboard is not offered.
        let offered = app.has_touchscreen() || login::desktop_osk_visible(app);
        if offered && !splash && (matches!(phase, Phase::Guard(_)) || login::shows_form(app)) {
            let resp = shell::spot(ui, "keyboard", Rect::from_min_size(window.right_top() - vec2(64.0, 0.0), Vec2::splat(32.0)), t!("Keyboard"));
            let on = login::desktop_osk_visible(app);
            let color = if resp.hovered() { Color32::WHITE } else if on { BLUE } else { s::TEXT_DIM };
            ui.painter().text(resp.rect.center(), egui::Align2::CENTER_CENTER, ui::icons::KEYBOARD, w::font(18.0), color);
            if s::tip_under(shell::hand(resp), t!("Keyboard")).clicked() {
                app.login.osk_manual = Some(!on);
            }
        }
        if shell::close_button(ui, window.right_top()) {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }
    true
}

/// Whether an account that could not sign in needs its password: its sign-in is
/// gone from this computer, or Steam refused it and it was removed.
fn needs_password(saved: &[SavedAccount], account: &str, error: &str) -> bool {
    error.starts_with("The saved sign-in for") || !saved.iter().any(|s| s.account_name == account)
}

/// A saved account didn't get in. As in Steam, the form asks for its password
/// if that helps; otherwise the list of accounts tells the error.
pub fn saved_failed(app: &mut SteamApp, account: String, error: &str) {
    if needs_password(&app.saved, &account, error) {
        login::add_account(app);
        app.login.account = account;
        app.login.osk_field = Some(LoginField::Password);
        app.login.password_error = Some("Your session expired".into());
    }
}

// ---------- the window ----------

/// The fill of the window, the pictures that drift over it and the lines at its edge.
fn ground(ui: &Ui, window: Rect, games: &[AppId]) {
    let p = ui.painter();
    let (top, low) = (hex(0x212328), hex(0x191a1e));
    let at = |k: f32| window.top() + k * SIZE[1];
    p.rect_filled(window.with_max_y(at(0.16)), 0, top);
    w::gradient(p, window.with_min_y(at(0.16)).with_max_y(at(0.42)), top, low, false);
    p.rect_filled(window.with_min_y(at(0.42)), 0, low);
    covers(ui, window, games);
    p.rect_stroke(window, 0, Stroke::new(1.0, Color32::from_black_alpha(0x4d)), StrokeKind::Inside);
    let light = Color32::from_rgba_unmultiplied(0x47, 0x47, 0x47, 0x4d);
    let inner = window.shrink(1.0);
    p.rect_filled(inner.with_max_y(inner.top() + 1.0), 0, light);
    p.rect_filled(inner.with_max_x(inner.left() + 1.0), 0, light);
}

/// Where the picture of the covers stands after `time` seconds: it goes from
/// its lower left corner to its upper right one and back.
fn drift(time: f64, window: Vec2, picture: Vec2) -> Vec2 {
    let k = (time / DRIFT) % 2.0;
    let k = if k > 1.0 { 2.0 - k } else { k } as f32;
    vec2((window.x - picture.x) * k, (window.y - picture.y) * (1.0 - k))
}

/// Steam shows a picture of game covers here, dark, slanted and slowly moving.
/// Here they are the covers of the games on this computer, if there are at
/// least six.
fn covers(ui: &Ui, window: Rect, games: &[AppId]) {
    if games.len() < 6 {
        return;
    }
    let picture = vec2(window.width() * 1.6, window.width() * 0.9);
    let from = window.min + drift(ui.input(|i| i.time), window.size(), picture);
    let middle = from + picture / 2.0;
    let size = vec2(0.12, 0.18) * picture.x;
    let step = size + Vec2::splat(0.008 * picture.x);
    let p = ui.painter().with_clip_rect(window);
    for (i, (column, row)) in (-5..=4).flat_map(|x| (-3..=2).map(move |y| (x, y))).enumerate() {
        let rect = Rect::from_min_size(pos2(column as f32 * step.x, (row as f32 + if column & 1 == 0 { 0.0 } else { 0.35 }) * step.y), size);
        let slanted = |at: Pos2| middle + cover::turned(at.to_vec2(), [20.0, -14.0, -17.0], 0.0, 1400.0);
        if !rect.width().is_normal() || !p.clip_rect().expand(size.y).contains(slanted(rect.center())) {
            continue;
        }
        // A small copy drawn five times as large is as soft as Steam's picture.
        let Some(texture) = w::cover_texture(ui, &[&art::capsule(games[i * 7 % games.len()])], size / 5.0) else { continue };
        // Brightest in the middle of the picture, gone at its sides.
        let light = |at: Pos2| {
            let d = (at - middle) / (picture * 0.5);
            Color32::from_white_alpha((80.0 * (1.0 - d.length()).clamp(0.0, 1.0)) as u8)
        };
        let whole = Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0));
        p.add(cover::bent(texture, whole, rect, [3, 4], slanted, light));
    }
    ui.ctx().request_repaint_after(std::time::Duration::from_millis(33));
}

/// Aurora's mark and name, where Steam has its own. With `back` an arrow
/// before it; true when that was clicked.
fn brand(ui: &Ui, room: Rect, back: bool) -> bool {
    let mut left = room.left() + SIDE - 1.0;
    let y = room.top() + 53.0;
    let mut clicked = false;
    if back {
        let resp = shell::hand(shell::spot(ui, "back", Rect::from_min_size(pos2(left, y - 16.0), vec2(20.0, 32.0)), t!("Back")));
        let color = if resp.hovered() { s::TEXT.gamma_multiply(0.9) } else { s::TEXT };
        let c = resp.rect.center() + vec2(-3.0, 0.0);
        ui.painter().line(vec![c + vec2(8.0, -9.5), c + vec2(-1.5, 0.0), c + vec2(8.0, 9.5)], Stroke::new(3.6, color));
        s::focus(ui, &resp, resp.rect, ROUND);
        clicked = resp.clicked();
        left += 32.0;
    }
    shell::mark(ui, Rect::from_min_size(pos2(left - 4.0, y - 23.0), Vec2::splat(46.0)), Color32::WHITE);
    s::line(ui.painter(), pos2(left + 50.0, y), Align::Min, i18n::BRAND, w::font_bold(27.0), Color32::WHITE);
    clicked
}

// ---------- pieces ----------

/// Underlined text of 12 points. `text` may name the part that is underlined: `a <1>link</1>`.
fn link(ui: &Ui, id: &str, at: Pos2, align: Align, text: &str, width: f32) -> Response {
    let (before, rest) = text.split_once("<1>").unwrap_or(("", text));
    let (named, after) = rest.split_once("</1>").unwrap_or((rest, ""));
    let layout = |color: Color32| {
        let mut job = egui::text::LayoutJob { halign: align, ..Default::default() };
        job.wrap.max_width = width;
        for (part, line) in [(before, false), (named, true), (after, false)] {
            let underline = if line { Stroke::new(1.0, color) } else { Stroke::NONE };
            job.append(part, 0.0, egui::TextFormat { underline, line_height: Some(16.0), ..egui::TextFormat::simple(w::font(12.0), color) });
        }
        ui.painter().layout_job(job)
    };
    let galley = layout(TEXT);
    let resp = shell::hand(shell::spot(ui, id, galley.rect.translate(at.to_vec2()), &format!("{before}{named}{after}")));
    let galley = if resp.hovered() { layout(hex(0xc9c9c9)) } else { galley };
    ui.painter().galley(at, galley, TEXT);
    s::focus(ui, &resp, resp.rect.expand(1.0), ROUND);
    resp
}

/// Text in the middle of `width`, its first line at `top`. Returns where it ends.
fn paragraph(ui: &Ui, top: Pos2, text: &str, font: FontId, height: f32, color: Color32, width: f32) -> f32 {
    let mut job = egui::text::LayoutJob { halign: Align::Center, ..Default::default() };
    job.wrap.max_width = width;
    job.append(text, 0.0, egui::TextFormat { line_height: Some(height), ..egui::TextFormat::simple(font, color) });
    let galley = ui.painter().layout_job(job);
    let end = top.y + galley.size().y;
    ui.painter().galley(top, galley, color);
    end
}

/// The title over a field and over the QR code: capitals of 12 points.
fn title(ui: &Ui, at: Pos2, text: &str, first: bool) {
    let (font, color) = if first { (w::font_medium(12.0), BLUE) } else { (w::font(12.0), TEXT) };
    let text = s::capitals(ui.painter(), text, font, 0.24, color);
    s::galley(ui.painter(), at + vec2(0.0, 7.5), Align::Min, text, color);
}

/// A field of 40 points.
fn field(ui: &mut Ui, rect: Rect, id: Id, name: &str, value: &mut String, masked: bool, wrong: bool) -> Response {
    let lit = ui.is_enabled() && ui.rect_contains_pointer(rect);
    let fill = if lit { FIELD_LIT } else { FIELD };
    let edge = if wrong { WRONG } else { FIELD };
    ui.painter().rect(rect, ROUND, fill, Stroke::new(1.0, edge), StrokeKind::Inside);
    let inner = Rect::from_min_max(rect.min + vec2(11.0, 0.0), rect.max - vec2(11.0, 0.0));
    let resp = ui.new_child(UiBuilder::new().max_rect(inner)).put(
        inner,
        egui::TextEdit::singleline(value)
            .id(id)
            .password(masked)
            .font(w::font(15.0))
            .text_color(Color32::WHITE)
            .frame(egui::Frame::NONE)
            .margin(egui::Margin::ZERO)
            .align(egui::Align2::LEFT_CENTER)
            .desired_width(inner.width()),
    );
    resp.widget_info(|| {
        let mut info = WidgetInfo::text_edit(true, String::new(), String::new(), "");
        info.label = Some(name.to_owned());
        info
    });
    resp.with_edit_menu()
}

/// A grey button of a message in this window.
fn grey_button(ui: &Ui, id: &str, center: Pos2, label: &str, dead: Option<&str>) -> (Response, f32) {
    let word = ui.painter().layout_no_wrap(label.to_owned(), w::font(16.0), Color32::PLACEHOLDER);
    let rect = Rect::from_center_size(center, vec2((word.size().x + 48.0).ceil(), 43.0));
    let resp = ui.interact(rect, ui.scope_id().with(id), if dead.is_some() { Sense::hover() } else { Sense::click() });
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, dead.is_none(), label));
    let fill = match (resp.is_pointer_button_down_on(), resp.hovered() && dead.is_none()) {
        (true, _) => hex(0x2f343e),
        (_, true) => hex(0x525b6a),
        _ => s::MENU,
    };
    let fade = if dead.is_some() { 0.5 } else { 1.0 };
    ui.painter().rect_filled(rect, ROUND, fill.gamma_multiply(fade));
    s::galley(ui.painter(), rect.center(), Align::Center, word, Color32::WHITE.gamma_multiply(fade));
    s::focus(ui, &resp, rect, ROUND);
    let resp = match dead {
        Some(why) => resp.on_hover_text(why),
        None => shell::hand(resp),
    };
    (resp, rect.width())
}

// ---------- name, password and QR code ----------

fn form(app: &mut SteamApp, ui: &mut Ui, room: Rect, phase: &Phase) {
    let busy = app.login.submitted && *phase == Phase::Connecting;
    if !matches!(app.login.osk_field, Some(LoginField::Account | LoginField::Password)) {
        app.login.osk_field = Some(if app.login.account.is_empty() { LoginField::Account } else { LoginField::Password });
    }
    let (left, top) = (room.left() + SIDE - 1.0, room.top() + 98.0);
    let right = room.right() - SIDE + 1.0 - QR;
    let column = Rect::from_min_max(pos2(left, top), pos2(right - 40.0, top + 240.0));
    let mut inner = ui.new_child(UiBuilder::new().id_salt("steam-form").max_rect(column));
    name_and_password(app, &mut inner, column, busy);
    qr_code(app, ui, pos2(right, top), phase);

    let y = room.top() + 402.0;
    if link(ui, "help", pos2(left, y - 8.0), Align::Min, t!("Get help signing in|steam"), f32::INFINITY).clicked() {
        crate::links::open_http("https://help.steampowered.com/wizard/HelpWithLogin");
    }
    let end = right + QR;
    let join = link(ui, "join", pos2(end, y - 8.0), Align::Max, t!("Create a Free Account"), f32::INFINITY);
    s::line(ui.painter(), pos2(join.rect.left() - 8.0, y + 0.5), Align::Max, t!("No Steam account yet?"), w::font(12.0), TEXT);
    if join.clicked() {
        crate::links::open_http("https://store.steampowered.com/join/");
    }
}

fn name_and_password(app: &mut SteamApp, ui: &mut Ui, column: Rect, busy: bool) {
    let wrong = app.login.password_error.is_some();
    let row = |y: f32, height: f32| Rect::from_min_size(column.min + vec2(0.0, y), vec2(column.width(), height));
    let (name_id, word_id) = (Id::unique("steam-login-name"), Id::unique("steam-login-password"));

    title(ui, row(0.0, 0.0).min, t!("Sign in with account name"), true);
    let name = field(ui, row(17.0, 40.0), name_id, t!("Sign in with account name"), &mut app.login.account, false, wrong);
    title(ui, row(69.0, 0.0).min, t!("Password"), false);
    let line = row(86.0, 40.0);
    // Steam has no such button: it shows what was typed.
    let eye = Rect::from_center_size(line.right_center() - vec2(20.0, 0.0), Vec2::splat(28.0));
    let typed = !app.login.password.is_empty();
    let hidden = !app.login.show_password;
    let word = field(ui, line, word_id, t!("Password"), &mut app.login.password, hidden, wrong);
    login::no_undo(&word);
    if typed {
        ui.painter().rect_filled(eye, ROUND, if ui.rect_contains_pointer(line) { FIELD_LIT } else { FIELD });
        let (icon, tip) = if hidden { (ui::icons::EYE, t!("Show")) } else { (ui::icons::EYE_SLASH, t!("Hide")) };
        let resp = shell::hand(shell::spot(ui, "eye", eye, tip));
        ui.painter().text(eye.center(), egui::Align2::CENTER_CENTER, icon, w::font(17.0), if resp.hovered() { Color32::WHITE } else { TEXT });
        s::focus(ui, &resp, eye, ROUND);
        if s::tip_under(resp, tip).clicked() {
            app.login.show_password = hidden;
        }
    }
    for (resp, which) in [(&name, LoginField::Account), (&word, LoginField::Password)] {
        if resp.gained_focus() || resp.clicked() {
            app.login.osk_field = Some(which);
        }
    }
    let free = !login::desktop_osk_visible(app) && !word.has_focus() && app.login.osk_field != Some(LoginField::Password);
    w::autofocus(&name, free && app.login.account.is_empty());
    w::autofocus(&word, !app.login.account.is_empty() && app.login.osk_field == Some(LoginField::Password) && app.login.password.is_empty() && !name.has_focus() && !busy);
    if std::mem::take(&mut app.login.refused) && !login::desktop_osk_visible(app) {
        word.request_focus();
    }
    let enter = (name.lost_focus() || word.lost_focus()) && ui.input(|i| i.key_pressed(Key::Enter));

    remember(app, ui, row(138.0, 20.0));

    let button = Rect::from_min_size(pos2((column.center().x - 135.0).round(), column.top() + 170.0), vec2(270.0, 43.0));
    if (sign_in(ui, button, busy) || enter) && !busy {
        // What is empty gets the keyboard, as in a form of the web.
        if app.login.account.trim().is_empty() {
            name.request_focus();
        } else if app.login.password.is_empty() {
            word.request_focus();
        } else {
            let command = app.login.submit_password();
            app.client.send(command);
        }
    }
    if let Some(e) = &app.login.password_error {
        paragraph(ui, pos2(column.center().x, column.top() + 225.0), &i18n::tr_dyn(e), w::font_medium(12.0), 15.0, WRONG, column.width());
    }
}

/// "Remember me". Without it the account is not kept on this computer.
fn remember(app: &mut SteamApp, ui: &mut Ui, row: Rect) {
    let word = ui.painter().layout_no_wrap(t!("Remember me").to_owned(), w::font(12.0), TEXT);
    let square = Rect::from_min_size(row.min, Vec2::splat(20.0));
    let whole = square.with_max_x(square.right() + 6.0 + word.size().x);
    let mut resp = ui.interact(whole, ui.scope_id().with("remember"), Sense::click());
    if resp.clicked() {
        app.login.forget = !app.login.forget;
        resp.mark_changed();
    }
    let on = !app.login.forget;
    resp.widget_info(|| WidgetInfo::selected(Role::CheckBox, true, on, t!("Remember me")));
    let k = ui.ctx().animate_bool_with_time(resp.id, on, 0.18);
    ui.painter().rect_filled(square, ROUND, if resp.hovered() { FIELD_LIT } else { FIELD });
    if k > 0.0 {
        s::tick(ui.painter(), square.shrink2(vec2(5.0, 5.5)), 2.0, Color32::WHITE, k);
    }
    if resp.has_focus() {
        ui.painter().rect_stroke(square, ROUND, Stroke::new(1.0, hex(0x06bfff)), StrokeKind::Outside);
    }
    s::galley(ui.painter(), pos2(square.right() + 6.0, row.center().y), Align::Min, word, TEXT);
    shell::hand(resp).on_hover_text(t!("Aurora then signs you in by itself, without your password and without a code."));
}

/// The blue button. Its light part grows under the pointer.
fn sign_in(ui: &mut Ui, rect: Rect, busy: bool) -> bool {
    let resp = ui.interact(rect, ui.scope_id().with("sign-in"), Sense::click());
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, !busy, t!("Sign in")));
    let from = if busy { 0.0 } else if resp.is_pointer_button_down_on() { 0.5 } else if resp.hovered() { 0.3 } else { 0.0 };
    let fade = if busy { 0.5 } else { 1.0 };
    let (light, dark) = (hex(0x06bfff).gamma_multiply(fade), hex(0x2d73ff).gamma_multiply(fade));
    let p = ui.painter();
    let (flat, slope) = rect.split_left_right_at_fraction(from);
    if from > 0.0 {
        p.rect_filled(flat, CornerRadius { ne: 0, se: 0, ..ROUND }, light);
        w::gradient_rounded(p, slope, light, dark, true, CornerRadius { nw: 0, sw: 0, ..ROUND });
    } else {
        w::gradient_rounded(p, slope, light, dark, true, ROUND);
    }
    if busy {
        s::busy_ring(ui, rect.center(), 10.5, 3.0);
    } else {
        s::line(p, rect.center(), Align::Center, t!("Sign in"), w::font(16.0), Color32::WHITE);
    }
    if resp.has_focus() {
        p.rect_stroke(rect, ROUND, Stroke::new(1.0, light), StrokeKind::Outside);
    }
    shell::hand(resp).clicked()
}

fn qr_code(app: &mut SteamApp, ui: &mut Ui, at: Pos2, phase: &Phase) {
    title(ui, at, t!("Or sign in with QR|steam"), true);
    let rect = Rect::from_min_size(at + vec2(0.0, 17.0), Vec2::splat(QR));
    match phase {
        Phase::Qr(url) => login::draw_qr(ui, &mut app.login.qr_cache, url, rect, 20.0),
        _ => {
            // The last code, too pale to be read, under what is going on.
            if let Some((url, ..)) = app.login.qr_cache.clone() {
                login::draw_qr(ui, &mut app.login.qr_cache, &url, rect, 20.0);
            }
            ui.painter().rect_filled(rect, 10, Color32::from_white_alpha(if app.login.qr_cache.is_some() { 0xd0 } else { 0xff }));
            let sign = Rect::from_center_size(rect.center(), Vec2::splat(64.0));
            ui.painter().rect_filled(sign, 3, Color32::from_black_alpha(0xbf));
            if app.login.qr_failed {
                let resp = shell::hand(shell::spot(ui, "new-code", sign, t!("Get a new code")));
                glyphs::paint(ui, sign.shrink(12.0), glyphs::RELOAD, Color32::WHITE);
                s::focus(ui, &resp, sign, 3);
                if s::tip_under(resp, t!("Get a new code")).clicked() {
                    app.login.qr_failed = false;
                }
            } else {
                s::busy_ring(ui, sign.center(), 10.5, 3.0);
            }
        }
    }
    let below = rect.center_bottom() + vec2(0.0, 8.0);
    if app.login.qr_failed {
        let why = app.state.last_error.as_deref().map(i18n::tr_dyn).unwrap_or_else(|| t!("This code has expired").into());
        paragraph(ui, below, &why, w::font_medium(12.0), 15.0, WRONG, QR);
    } else if link(ui, "app", below, Align::Center, t!("Scan this code with the <1>Steam Mobile App</1> to sign in"), QR).clicked() {
        crate::links::open_http("https://store.steampowered.com/mobile");
    }
}

/// The keyboard for touch screens, under the window that Steam has.
fn keyboard(app: &mut SteamApp, ui: &mut Ui, t: &Theme, window: Rect, code: bool) {
    let rect = window.with_min_y(window.top() + SIZE[1]).shrink2(vec2(SIDE, 4.0));
    let mut inner = ui.new_child(UiBuilder::new().id_salt("steam-osk").max_rect(rect));
    let go = if code || app.login.osk_field == Some(LoginField::Account) { t!("Continue") } else { t!("Sign in") };
    let Some(key) = crate::bigpicture::login::draw_desktop(&mut inner, &mut app.login.osk, t, go) else { return };
    let busy = app.login.submitted && app.state.phase == Phase::Connecting;
    let command = if code { login::apply_guard_osk_key(&mut app.login, key) } else { login::apply_form_osk_key(&mut app.login, key, busy) };
    if let Some(command) = command {
        app.client.send(command);
    }
}

// ---------- codes ----------

fn guard(app: &mut SteamApp, ui: &mut Ui, room: Rect, guards: &[Guard]) {
    let code = guards.iter().find(|g| g.needs_code());
    let confirm = guards.iter().find(|g| matches!(g, Guard::DeviceConfirmation | Guard::EmailConfirmation));
    let (x, top) = (room.center().x, room.top() + 90.0);
    let mobile = !matches!(code.or(confirm), Some(Guard::EmailCode { .. } | Guard::EmailConfirmation));
    account_line(ui, pos2(x, top + 11.0), &app.login.account);

    let (help, page) = if mobile {
        (t!("I can't use my Steam Mobile App any more"), "https://help.steampowered.com/wizard/HelpWithLoginInfo?lost=8&issueid=402")
    } else {
        (t!("I can't open the mailbox for this account any more"), "https://help.steampowered.com/wizard/HelpWithSteamGuardCode")
    };
    let mut y = match (confirm, code) {
        (Some(how), _) if code.is_none() || !app.steam.login.code => {
            let text = match how {
                Guard::EmailConfirmation => t!("Open the confirmation link Steam emailed you."),
                _ => t!("Approve this sign-in in the <1>Steam Mobile App</1>…"),
            };
            let end = confirm_box(ui, pos2(x, top + 46.0), text, *how == Guard::EmailConfirmation);
            if code.is_some() {
                if link(ui, "code", pos2(x, end + 24.0), Align::Center, t!("Enter a code instead"), f32::INFINITY).clicked() {
                    app.steam.login.code = true;
                }
                end + 60.0
            } else {
                end + 24.0
            }
        }
        (_, Some(code)) => code_box(app, ui, pos2(x, top + 36.0), code) + 14.0,
        _ => top + 46.0,
    };
    y = y.min(room.top() + 400.0);
    if link(ui, "help", pos2(x, y), Align::Center, help, room.width() - 2.0 * SIDE).clicked() {
        crate::links::open_http(page);
    }
}

/// "Account: name". A QR code names nobody.
fn account_line(ui: &Ui, at: Pos2, account: &str) {
    if account.is_empty() {
        return;
    }
    let whole = t!("Account: {name}", name = "\u{1}");
    let mut job = egui::text::LayoutJob::default();
    for (i, part) in whole.split('\u{1}').enumerate() {
        if i == 1 {
            job.append(account, 0.0, egui::TextFormat::simple(w::font_medium(18.0), Color32::WHITE));
        }
        job.append(part, 0.0, egui::TextFormat::simple(w::font_medium(18.0), TEXT));
    }
    let galley = ui.painter().layout_job(job);
    s::galley(ui.painter(), at, Align::Center, galley, TEXT);
}

/// Waiting for a tap on the phone, or for the link in the mail. Returns its lower edge.
fn confirm_box(ui: &Ui, top: Pos2, text: &str, mail: bool) -> f32 {
    let text = text.replace("<1>", "").replace("</1>", "");
    let mut job = egui::text::LayoutJob::default();
    job.wrap.max_width = 340.0;
    job.append(&text, 0.0, egui::TextFormat { line_height: Some(24.0), ..egui::TextFormat::simple(w::font_medium(18.0), Color32::WHITE) });
    let galley = ui.painter().layout_job(job);
    let size = vec2(20.0 + 100.0 + 20.0 + galley.size().x + 20.0, 150.0);
    let rect = Rect::from_min_size(pos2((top.x - size.x / 2.0).round(), top.y), size);
    ui.painter().rect_filled(rect, ROUND, FIELD);
    let picture = Rect::from_center_size(pos2(rect.left() + 70.0, rect.center().y), Vec2::splat(92.0));
    glyphs::paint(ui, picture, if mail { glyphs::MAIL } else { glyphs::PHONE }, BLUE);
    ui.painter().galley(pos2(rect.left() + 140.0, rect.center().y - galley.size().y / 2.0), galley, Color32::WHITE);
    rect.bottom()
}

/// The five squares and what goes in them. Returns the lower edge of the box.
fn code_box(app: &mut SteamApp, ui: &mut Ui, top: Pos2, code: &Guard) -> f32 {
    app.login.osk_field = Some(LoginField::GuardCode);
    let mail = matches!(code, Guard::EmailCode { .. });
    let hint = match code {
        Guard::EmailCode { hint } if !hint.is_empty() => t!("Steam emailed a code to {email}. Type it here", email = "\u{1}").replace('\u{1}', hint),
        Guard::EmailCode { .. } => t!("Enter the code Steam emailed you").to_owned(),
        _ => t!("Type the code that the Steam Mobile App shows").to_owned(),
    };
    let wrong = app.state.guard_error.clone();
    let shift = if wrong.is_some() { 17.0 } else { 0.0 };
    let rect = Rect::from_min_size(pos2((top.x - 210.0).round(), top.y), vec2(420.0, 183.0 + shift));
    ui.painter().rect_filled(rect, ROUND, FIELD);
    if let Some(e) = &wrong {
        paragraph(ui, pos2(rect.center().x, rect.top() + 14.0), &i18n::tr_dyn(e), w::font_medium(12.0), 15.0, WRONG, 380.0);
    }
    let tray = Rect::from_min_size(rect.min + vec2(41.0, 20.0 + shift), vec2(338.0, 68.0));
    if squares(ui, tray, &mut app.login.code, wrong.is_some()) {
        app.state.guard_error = None;
        app.steam.login.sent = true;
        app.client.send(Command::SubmitCode(std::mem::take(&mut app.login.code)));
    }
    // Until Steam has answered. Another code can be typed all the same.
    app.steam.login.sent &= wrong.is_none() && app.login.code.is_empty();
    if app.steam.login.sent {
        ui.painter().rect_filled(tray, ROUND, Color32::from_black_alpha(0x77));
        s::busy_ring(ui, tray.center(), 10.5, 3.0);
    }
    let y = tray.bottom() + 41.5;
    let mark = if mail { glyphs::MAIL } else { glyphs::PHONE };
    glyphs::paint(ui, Rect::from_center_size(pos2(rect.right() - 58.0, y), Vec2::splat(56.0)), mark, BLUE);
    let text = pos2(rect.left() + 32.0 + 140.0, 0.0);
    let height = ui.painter().layout(hint.clone(), w::font(16.0), Color32::WHITE, 280.0).rows.len() as f32 * 20.0;
    paragraph(ui, pos2(text.x, y - height / 2.0), &hint, w::font(16.0), 20.0, Color32::WHITE, 280.0);
    rect.bottom()
}

/// One field that looks like five squares. True once the last sign is typed.
fn squares(ui: &mut Ui, tray: Rect, code: &mut String, wrong: bool) -> bool {
    ui.painter().rect(tray, ROUND, hex(0x2b2e33), Stroke::new(1.0, if wrong { WRONG } else { Color32::TRANSPARENT }), StrokeKind::Inside);
    // The text itself is not shown: each sign stands in its square.
    let mut inner = ui.new_child(UiBuilder::new().max_rect(tray));
    inner.visuals_mut().text_cursor.stroke = Stroke::NONE;
    inner.visuals_mut().selection.bg_fill = Color32::TRANSPARENT;
    let resp = inner.put(
        tray,
        egui::TextEdit::singleline(code)
            .id(Id::unique("steam-login-code"))
            .char_limit(5)
            .text_color(Color32::TRANSPARENT)
            .frame(egui::Frame::NONE)
            .desired_width(tray.width()),
    );
    login::no_undo(&resp);
    w::autofocus(&resp, code.is_empty());
    *code = code.trim().to_uppercase();
    let signs: Vec<char> = code.chars().collect();
    for i in 0..5 {
        let left = tray.left() + 29.0 + 60.0 * i as f32;
        let line = Rect::from_min_size(pos2(left, tray.top() + 45.0), vec2(40.0, 2.0));
        let next = resp.has_focus() && i == signs.len().min(4);
        ui.painter().rect_filled(line, 0, if next { BLUE } else { Color32::from_rgba_unmultiplied(0xaf, 0xaf, 0xaf, 0x40) });
        if let Some(sign) = signs.get(i) {
            s::line(ui.painter(), pos2(left + 20.0, tray.top() + 28.0), Align::Center, &sign.to_string(), w::font_medium(28.0), Color32::WHITE);
        }
    }
    resp.with_edit_menu();
    signs.len() == 5
}

// ---------- saved accounts ----------

/// The width of a tile for `count` accounts beside the narrower one that adds
/// another: 100 points, less when they would not fit.
fn tile_width(room: f32, count: usize) -> f32 {
    ((room - 20.0 * count as f32) / (count as f32 + 0.6)).min(100.0)
}

fn accounts(app: &mut SteamApp, ui: &mut Ui, room: Rect) {
    let (x, y) = (room.center().x, room.top() + 170.0);
    s::line(ui.painter(), pos2(x, y - 35.0), Align::Center, t!("Who's playing?"), w::font_bold(28.0), s::TEXT);
    // A sign-out by the person is no error.
    if let Some(e) = app.state.last_error.as_ref().filter(|e| *e != "Logged out") {
        paragraph(ui, pos2(x, y - 14.0), &i18n::tr_dyn(e), w::font(13.0), 17.0, hex(0xd75a5a), room.width() - 2.0 * SIDE);
    }
    let saved = app.saved.clone();
    match choose(ui, pos2(x, y), room.width() - 2.0 * (SIDE - 1.0), &saved, 0.0).0 {
        Some(Pick::Use(account)) => login::sign_in_saved(app, account),
        Some(Pick::Forget(account)) => login::forget(app, &account),
        Some(Pick::Add) => login::add_account(app),
        None => {}
    }
    ask_each_time(app, ui, pos2(x, y + 172.0), room.width() - 2.0 * SIDE);
}

/// What was picked among the accounts.
pub(super) enum Pick {
    Use(String),
    Forget(String),
    Add,
}

/// The most accounts beside each other whose tiles are `least` points wide.
fn per_row(room: f32, count: usize, least: f32) -> usize {
    (1..=count).rev().find(|n| tile_width(room, *n) >= least).unwrap_or(1)
}

/// The accounts beside each other and the plus after them, around `top`, within
/// `room` points, in as many rows as it takes for tiles of `least` points.
/// Returns the height of it too, with the names under the tiles.
pub(super) fn choose(ui: &mut Ui, top: Pos2, room: f32, saved: &[SavedAccount], least: f32) -> (Option<Pick>, f32) {
    let count = per_row(room, saved.len(), least);
    let width = tile_width(room, count);
    let sides = Rangef::new(top.x - room / 2.0, top.x + room / 2.0);
    let (rows, high) = (saved.len().div_ceil(count), width + 52.0);
    let mut pick = None;
    for (i, row) in saved.chunks(count).enumerate() {
        let last = i + 1 == rows;
        let whole = row.len() as f32 * (width + 20.0) + if last { 0.6 * width } else { -20.0 };
        let mut at = pos2((top.x - whole / 2.0).round(), top.y + 6.0 + i as f32 * high);
        for account in row {
            match tile(ui, at, width, sides, account) {
                Some(true) => pick = Some(Pick::Use(account.account_name.clone())),
                Some(false) => pick = Some(Pick::Forget(account.account_name.clone())),
                None => {}
            }
            at.x += width + 20.0;
        }
        if last && plus(ui, at, width, sides) {
            pick = Some(Pick::Add);
        }
    }
    (pick, (rows as f32 * high).max(152.0))
}

/// The switch that brings the chooser up at every start, under `top` and at
/// most `width` wide. Returns its height.
pub(super) fn ask_each_time(app: &SteamApp, ui: &mut Ui, top: Pos2, width: f32) -> f32 {
    let mut ask = app.prefs.ask_account;
    let label = ui.painter().layout(t!("Aurora shows your accounts at every start").to_owned(), w::font(14.0), s::TEXT, width - 50.0);
    let size = vec2(label.size().x + 12.0 + 38.0, label.size().y.max(26.0));
    let row = Rect::from_min_size(pos2(top.x - size.x / 2.0, top.y), size);
    let more: f32 = label.rows.iter().skip(1).map(|r| r.size.y).sum();
    s::galley(ui.painter(), row.left_center() - vec2(0.0, more / 2.0), Align::Min, label, s::TEXT);
    let place = Rect::from_min_size(pos2(row.right() - 38.0, row.center().y - 11.0), vec2(38.0, 24.0));
    if s::switch(&mut ui.new_child(UiBuilder::new().id_salt("steam-ask").max_rect(place)), &mut ask).changed() {
        app.shared_flags().lock().unwrap().ask_account = ask;
    }
    size.y
}

/// How far a tile is out: under the pointer or with the keyboard on it.
fn lifted(ui: &Ui, resp: &Response, held: bool) -> f32 {
    egui::emath::easing::quadratic_in_out(ui.ctx().animate_bool_with_time(resp.id.with("up"), resp.hovered() || resp.has_focus() || held, 0.24))
}

/// The names under a tile, which show once it is lifted. Long ones of the outer
/// tiles move in until they are within `room`.
fn names(ui: &Ui, center: f32, top: f32, k: f32, room: Rangef, first: &str, second: &str) {
    if k <= 0.0 {
        return;
    }
    for (y, text, font, color) in [(16.0, first, w::font_medium(18.0), Color32::WHITE), (36.0, second, w::font(14.0), s::TEXT_DIM)] {
        let text = s::cut(ui.painter(), text, font, color.gamma_multiply(k), room.span());
        let half = text.size().x / 2.0;
        let x = center.max(room.min + half).min(room.max - half);
        s::galley(ui.painter(), pos2(x, top + y), Align::Center, text, Color32::WHITE);
    }
}

/// An account. `Some(true)`: sign in with it, `Some(false)`: remove it.
fn tile(ui: &mut Ui, at: Pos2, width: f32, room: Rangef, account: &SavedAccount) -> Option<bool> {
    let place = Rect::from_min_size(at, Vec2::splat(width));
    let name = if account.persona_name.is_empty() { &account.account_name } else { &account.persona_name };
    let id = ui.scope_id().with(("account", &account.account_name));
    let resp = ui.interact(place, id, Sense::click());
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, format!("{name} ({})", account.account_name)));
    // The button stands on the picture and goes up with it, so its place needs
    // to know first how far that is out: the state is the one of the last frame.
    let more_id = id.with("more");
    let before = ui.ctx().read_response(more_id);
    let held = before.as_ref().is_some_and(|more| egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(more)));
    let over = before.is_some_and(|more| more.hovered() || more.has_focus());
    let k = lifted(ui, &resp, held || over);
    let dots = Rect::from_min_size(place.max - vec2(32.0, 32.0 + 6.0 * k), Vec2::splat(30.0));
    let more = shell::hand(ui.interact(dots, more_id, Sense::click()));
    more.widget_info(|| WidgetInfo::labeled(Role::Button, true, t!("Remove Account")));

    let rect = place.translate(vec2(0.0, -6.0 * k));
    let p = ui.painter();
    p.add(egui::Shadow { offset: [0, 4], blur: 12, spread: 3, color: Color32::from_black_alpha(0x80) }.as_shape(rect, 0));
    p.rect_filled(rect, 0, hex(0x1c1c21));
    w::paint_cover(ui, rect, &art::avatar_full(account.avatar_hash.as_deref()), CornerRadius::ZERO);
    p.rect_stroke(rect, 0, Stroke::new(2.0, w::mix(s::CARD, Color32::WHITE, k)), StrokeKind::Inside);
    names(ui, rect.center().x, place.bottom(), k, room, name, &account.account_name);
    if k > 0.0 {
        let light = Color32::WHITE.gamma_multiply(k * if over || held { 1.0 } else { 0.7 });
        p.rect_filled(dots, ROUND, s::MENU.gamma_multiply(k * if over || held { 1.0 } else { 0.7 }));
        glyphs::paint(ui, dots.shrink(7.0), glyphs::MORE, light);
    }
    let mut remove = false;
    s::menu_under(&more, 0, |ui| {
        let word = ui.painter().layout_no_wrap(account.account_name.clone(), w::font(13.0), s::TEXT);
        let (head, _) = ui.allocate_exact_size(vec2(word.size().x + 78.0, 48.0), Sense::hover());
        s::avatar_in(ui, Rect::from_min_size(head.min + vec2(18.0, 8.0), Vec2::splat(32.0)), &art::avatar(account.avatar_hash.as_deref()), None);
        s::galley(ui.painter(), pos2(head.left() + 60.0, head.center().y), Align::Min, word, s::TEXT);
        remove = s::menu_item(ui, t!("Remove Account")).clicked();
        if remove {
            ui.close();
        }
    });
    if remove {
        return Some(false);
    }
    shell::hand(resp).clicked().then_some(true)
}

/// "Add Account", 0.6 times as wide as an account.
fn plus(ui: &Ui, at: Pos2, width: f32, room: Rangef) -> bool {
    let place = Rect::from_min_size(at + vec2(0.0, 0.2 * width), Vec2::splat(0.6 * width));
    let resp = shell::spot(ui, "add-account", place, t!("Add account"));
    let k = lifted(ui, &resp, false);
    let rect = place.translate(vec2(0.0, -6.0 * k));
    let p = ui.painter();
    if k > 0.0 {
        p.add(egui::Shadow { offset: [0, 4], blur: 12, spread: 3, color: Color32::from_black_alpha((128.0 * k) as u8) }.as_shape(rect, 0));
        p.rect_filled(rect, 0, hex(0x191a1e).gamma_multiply(k));
        p.rect_stroke(rect, 0, Stroke::new(2.0, Color32::WHITE.gamma_multiply(k)), StrokeKind::Inside);
    }
    let cross = rect.shrink(rect.width() / 6.0);
    p.hline(cross.x_range(), cross.center().y, Stroke::new(3.0, Color32::WHITE));
    p.vline(cross.center().x, cross.y_range(), Stroke::new(3.0, Color32::WHITE));
    names(ui, rect.center().x, at.y + width, k, room, t!("Add account"), "");
    shell::hand(resp).clicked()
}

// ---------- while it works, and when it does not ----------

fn signing_in(app: &mut SteamApp, ui: &mut Ui, room: Rect) {
    let who = app.login.signing_in.as_ref().and_then(|a| app.saved.iter().find(|s| s.account_name == *a)).cloned();
    let x = room.center().x;
    // Steam has its spinner of 100 points here, 24 over the text.
    let top = room.top() + 114.0;
    s::busy_ring(ui, pos2(x, top + 50.0), 34.0, 5.0);
    s::line(ui.painter(), pos2(x, top + 135.0), Align::Center, t!("Logging in…"), w::font(18.0), Color32::WHITE);
    if let Some(account) = who {
        let name = if account.persona_name.is_empty() { account.account_name.clone() } else { account.persona_name.clone() };
        let word = ui.painter().layout_no_wrap(name, w::font(16.0), s::TEXT);
        let left = (x - (38.0 + word.size().x) / 2.0).round();
        let avatar = Rect::from_min_size(pos2(left, top + 192.0), Vec2::splat(32.0));
        if !w::paint_cover(ui, avatar, &art::avatar(account.avatar_hash.as_deref()), CornerRadius::ZERO) {
            ui.painter().rect_filled(avatar, 0, s::MENU);
        }
        s::galley(ui.painter(), pos2(left + 38.0, avatar.center().y), Align::Min, word, s::TEXT);
    }
    // Steam can only be closed here.
    let word = ui.painter().layout_no_wrap(t!("Cancel").to_owned(), w::font(13.0), Color32::WHITE);
    let button = Rect::from_center_size(pos2(x, top + 262.0), vec2(word.size().x + 32.0, 24.0));
    let resp = shell::hand(shell::spot(ui, "cancel", button, t!("Cancel")));
    let k = shell::over(ui, &resp, 0.15);
    ui.painter().rect_filled(button, ROUND, Color32::from_white_alpha((26.0 + 20.0 * k) as u8));
    s::galley(ui.painter(), button.center(), Align::Center, word, Color32::WHITE);
    s::focus(ui, &resp, button, ROUND);
    if resp.clicked() {
        login::cancel(app);
    }
}

/// A saved account that could not reach Steam.
fn connection_error(app: &mut SteamApp, ui: &mut Ui, room: Rect) {
    let Some(err) = app.login.connection_error.clone() else { return };
    let (x, width) = (room.center().x, room.width() - 2.0 * SIDE);
    let mut y = room.top() + 110.0;
    s::line(ui.painter(), pos2(x, y + 14.0), Align::Center, t!("Connection Problem"), w::font_bold(22.0), Color32::WHITE);
    y = paragraph(ui, pos2(x, y + 40.0), t!("Steam can't be reached right now. Try again in a little while."), w::font(16.0), 20.0, Color32::WHITE, width) + 24.0;
    let offline = if err.offline_ready { t!("Offline mode still works.") } else { t!("Offline mode needs one online sign-in on this PC first.") };
    y = paragraph(ui, pos2(x, y), offline, w::font(16.0), 20.0, Color32::WHITE, width) + 24.0;

    // The width of a button is known once it is painted: the middle is kept for the next frame.
    let id = ui.scope_id().with("error-buttons");
    let (a, b) = ui.data(|d| d.get_temp::<(f32, f32)>(id)).unwrap_or((130.0, 230.0));
    let left = x - (a + 12.0 + b) / 2.0;
    let dead = (!err.offline_ready).then(|| t!("Sign in online once on this PC first, so your library can be kept for offline use."));
    let (retry, a) = grey_button(ui, "retry", pos2(left + a / 2.0, y + 21.5), t!("Retry"), None);
    let (offline, b) = grey_button(ui, "offline", pos2(left + a + 12.0 + b / 2.0, y + 21.5), t!("Enter Offline Mode"), dead);
    if ui.data(|d| d.get_temp::<(f32, f32)>(id)) != Some((a, b)) {
        ui.data_mut(|d| d.insert_temp(id, (a, b)));
        ui.ctx().request_repaint();
    }
    if retry.clicked() || offline.clicked() {
        crate::offline_ui::try_again(app, &err.account, offline.clicked());
    }

    // Aurora's own: Steam always asks.
    if err.offline_ready {
        let label = t!("Next time, start in offline mode by itself when Steam can't be reached");
        let row = Rect::from_min_size(pos2(room.left() + SIDE, y + 67.0), vec2(width, 26.0));
        let mut inner = ui.new_child(UiBuilder::new().id_salt("steam-auto-offline").max_rect(row));
        inner.vertical_centered(|ui| s::check(ui, &mut app.prefs.auto_offline, w::text(label, 13.0, s::TEXT_DIM)));
    }
    // What went wrong, where Steam has the number of the error.
    s::line(ui.painter(), pos2(room.right() - 10.0, room.top() + 408.0), Align::Max, &i18n::tr_dyn(&err.message), w::font(12.0), hex(0x555555));
}

/// The first start: Steam's installer asks for the language, Aurora does it here.
fn language(app: &mut SteamApp, ui: &mut Ui, t: &Theme, room: Rect) {
    let Some(mut pick) = app.ask_language else { return };
    let (left, top) = (room.left() + SIDE - 1.0, room.top() + 98.0);
    s::line(ui.painter(), pos2(left, top + 12.0), Align::Min, &t!("Welcome to {brand}", brand = i18n::BRAND), w::font_bold(22.0), Color32::WHITE);
    s::line(ui.painter(), pos2(left, top + 40.0), Align::Min, t!("Choose your language. You can change it later in Settings."), w::font(13.0), TEXT);
    let column = Rect::from_min_size(pos2(left, top + 62.0), vec2(300.0, 200.0));
    let mut inner = ui.new_child(UiBuilder::new().id_salt("steam-language").max_rect(column));
    for lang in i18n::Lang::ALL {
        if w::wide_chip(&mut inner, t, lang.native_name(), pick == lang, column.width()).clicked() {
            pick = lang;
            // Show the window in it right away.
            i18n::set_language(lang);
        }
        inner.add_space(2.0);
    }
    app.ask_language = Some(pick);
    let place = Rect::from_min_size(pos2(room.right() - SIDE - 160.0, room.top() + 340.0), vec2(160.0, 43.0));
    let mut inner = ui.new_child(UiBuilder::new().id_salt("steam-language-go").max_rect(place));
    let go = s::button_sized(&mut inner, t!("Continue"), s::Look::Blue, 43.0, 16.0, 160.0).clicked();
    if go || ui.input(|i| i.key_pressed(Key::Enter)) {
        login::set_language(app, pick);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The rectangles that `add` paints in a window of the size of Steam's.
    fn rects(add: impl FnMut(&mut Ui)) -> Vec<(Rect, Color32)> {
        let mut add = add;
        let ctx = egui::Context::default();
        ui::install_fonts(&ctx);
        Theme { widget_style: ui::WidgetStyle::Steam, ..Theme::nevko() }.apply(&ctx);
        let screen = Rect::from_min_size(Pos2::ZERO, SIZE.into());
        let mut out = ctx.run_ui(egui::RawInput { screen_rect: Some(screen), ..Default::default() }, |ui| add(ui));
        out.textures_delta.clear();
        out.shapes.iter().filter_map(|s| if let egui::Shape::Rect(r) = &s.shape { Some((r.rect, r.fill)) } else { None }).collect()
    }

    #[test]
    fn the_code_goes_out_with_its_fifth_sign() {
        for (typed, whole, done) in [("ab1", "AB1", false), ("ab12c", "AB12C", true), ("", "", false)] {
            let mut code = typed.to_owned();
            let mut sent = false;
            let found = rects(|ui| sent = squares(ui, Rect::from_min_size(pos2(181.0, 146.0), vec2(338.0, 68.0)), &mut code, false));
            assert_eq!((code.as_str(), sent), (whole, done), "{typed}");
            let lines: Vec<_> = found.iter().filter(|(r, _)| r.height() == 2.0).map(|(r, _)| (r.left(), r.width())).collect();
            assert_eq!(lines, [(210.0, 40.0), (270.0, 40.0), (330.0, 40.0), (390.0, 40.0), (450.0, 40.0)]);
        }
    }

    #[test]
    fn ctrl_z_does_not_bring_back_a_code() {
        let ctx = egui::Context::default();
        ui::install_fonts(&ctx);
        Theme { widget_style: ui::WidgetStyle::Steam, ..Theme::nevko() }.apply(&ctx);
        let (mut code, mut sent) = (String::new(), Vec::new());
        for i in 0..40 {
            let events = match i {
                2..=5 => vec![egui::Event::Text("ab12"[i - 2..i - 1].into())],
                // egui keeps what stands still for a second.
                12 => vec![egui::Event::Text("c".into())],
                30 => vec![egui::Event::Key { key: Key::Z, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::COMMAND }],
                _ => vec![],
            };
            let screen = Rect::from_min_size(Pos2::ZERO, SIZE.into());
            let mut out = ctx.run_ui(egui::RawInput { screen_rect: Some(screen), focused: true, time: Some(i as f64 * 0.5), events, ..Default::default() }, |ui| {
                if squares(ui, Rect::from_min_size(pos2(181.0, 146.0), vec2(338.0, 68.0)), &mut code, false) {
                    sent.push(std::mem::take(&mut code));
                }
            });
            out.textures_delta.clear();
        }
        assert_eq!((code.as_str(), sent), ("", vec!["AB12C".to_owned()]));
    }

    #[test]
    fn a_saved_account_without_a_sign_in_needs_its_password() {
        let saved = [SavedAccount { account_name: "demo".into(), steam_id: 1, persona_name: String::new(), avatar_hash: None, persona_state: None, refresh_token: String::new(), guard_data: None }];
        assert!(needs_password(&saved, "demo", "The saved sign-in for demo isn't available. Sign in with your password."));
        assert!(needs_password(&[], "demo", "Access denied"));
        assert!(!needs_password(&saved, "demo", "Steam is busy"));
    }

    fn account(name: &str, persona: &str) -> SavedAccount {
        SavedAccount { account_name: name.into(), steam_id: 1, persona_name: persona.into(), avatar_hash: None, persona_state: None, refresh_token: String::new(), guard_data: None }
    }

    /// Frames of the list of accounts, 0.1 s apart, with these events: what was
    /// picked in them, and what the last one painted.
    fn chooser(ctx: &egui::Context, saved: &[SavedAccount], frames: Vec<Vec<egui::Event>>) -> (Option<Pick>, Vec<egui::Shape>) {
        ui::install_fonts(ctx);
        egui_extras::install_image_loaders(ctx);
        Theme { widget_style: ui::WidgetStyle::Steam, ..Theme::nevko() }.apply(ctx);
        let (mut pick, mut shapes) = (None, Vec::new());
        for (i, events) in frames.into_iter().enumerate() {
            let screen = Rect::from_min_size(Pos2::ZERO, SIZE.into());
            let mut out = ctx.run_ui(egui::RawInput { screen_rect: Some(screen), focused: true, time: Some(i as f64 * 0.1), events, ..Default::default() }, |ui| {
                pick = pick.take().or(choose(ui, pos2(350.0, 171.0), 618.0, saved, 0.0).0);
            });
            out.textures_delta.clear();
            shapes = out.shapes.into_iter().map(|s| s.shape).collect();
        }
        (pick, shapes)
    }

    #[test]
    fn the_whole_button_on_an_account_opens_its_menu() {
        let saved = [account("demo", ""), account("ferris", "")];
        let moved = |to: Pos2| [vec![egui::Event::PointerMoved(to)], vec![], vec![], vec![], vec![]];
        // The button that a lifted tile paints.
        let (_, shapes) = chooser(&egui::Context::default(), &saved, moved(pos2(250.0, 220.0)).to_vec());
        let button = shapes.iter().find_map(|s| if let egui::Shape::Rect(r) = s { (r.rect.size() == vec2(30.0, 30.0)).then_some(r.rect) } else { None }).unwrap();
        for at in [button.center_top() + vec2(0.0, 1.0), button.center(), button.center_bottom() - vec2(0.0, 1.0)] {
            let ctx = egui::Context::default();
            let press = |pressed| vec![egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() }];
            let frames = [moved(pos2(250.0, 220.0)), moved(at)].concat().into_iter().chain([press(true), press(false), vec![]]).collect();
            assert!(chooser(&ctx, &saved, frames).0.is_none(), "{at:?} on {button:?} signs in");
            assert!(egui::Popup::is_any_open(&ctx), "{at:?} on {button:?}");
        }
    }

    #[test]
    fn long_names_stay_inside_the_window() {
        let saved: Vec<_> = (1..=5).map(|n| account(&format!("a_rather_long_account_name_{n}"), "A nickname of thirty-two signs..")).collect();
        for x in [90.0, 350.0, 540.0] {
            let (_, shapes) = chooser(&egui::Context::default(), &saved, [vec![egui::Event::PointerMoved(pos2(x, 220.0))]].into_iter().chain(vec![vec![]; 4]).collect());
            let names: Vec<Rect> = shapes.iter().filter_map(|s| if let egui::Shape::Text(t) = s { t.galley.text().starts_with("A nick").then_some(Rect::from_min_size(t.pos, t.galley.size())) } else { None }).collect();
            assert_eq!(names.len(), 1, "at {x}");
            assert!(names[0].left() >= 40.9 && names[0].right() <= 659.1, "at {x}: {names:?}");
        }
    }

    #[test]
    fn the_accounts_always_fit_beside_the_plus() {
        assert_eq!(tile_width(618.0, 1), 100.0);
        assert_eq!(tile_width(618.0, 4), 100.0);
        for count in 1..=12 {
            let width = tile_width(618.0, count);
            assert!(width > 20.0 && count as f32 * (width + 20.0) + 0.6 * width <= 618.1, "{count}: {width}");
        }
        // One row in the window. The dialog has 536 points, 336 in Small Mode and 166 in its smallest window.
        assert_eq!([(618.0, 12, 0.0), (536.0, 5, 40.0), (336.0, 2, 40.0), (336.0, 9, 40.0), (166.0, 9, 40.0)].map(|(room, count, least)| per_row(room, count, least)), [12, 5, 2, 5, 2]);
    }

    #[test]
    fn the_pictures_cover_the_window_all_the_way() {
        let (window, picture) = (vec2(700.0, 440.0), vec2(1120.0, 630.0));
        assert_eq!(drift(0.0, window, picture), vec2(0.0, -190.0));
        assert_eq!(drift(60.0, window, picture), vec2(-420.0, 0.0));
        assert_eq!(drift(120.0, window, picture), drift(0.0, window, picture));
        for second in 0..240 {
            let at = drift(second as f64, window, picture);
            assert!(at.x <= 0.0 && at.y <= 0.0 && at.x + picture.x >= window.x && at.y + picture.y >= window.y, "{second}: {at}");
        }
    }

    #[test]
    fn the_button_and_the_check_box_have_steams_places() {
        let found = rects(|ui| {
            sign_in(ui, Rect::from_min_size(pos2(95.0, 269.0), vec2(270.0, 43.0)), false);
        });
        assert!(found.iter().all(|(r, _)| r.width() <= 271.0), "{found:?}");
        let mut value = String::new();
        let found = rects(|ui| {
            field(ui, Rect::from_min_size(pos2(41.0, 116.0), vec2(378.0, 40.0)), Id::unique("test"), "", &mut value, false, false);
        });
        assert!(found.contains(&(Rect::from_min_size(pos2(41.0, 116.0), vec2(378.0, 40.0)), FIELD)), "{found:?}");
    }
}
