//! The settings of a group chat in a window of their own: the name and the
//! picture, the channels, the roles and what they may do, the links, who was
//! invited and who is banned. What I may not change is not offered.

use super::friends::{self as list, cut, hand, over, spot};
use super::{chat, friends_dialogs, friends_menu as menu, glyphs, group_dialogs, settings_window as window};
use crate::app::SteamApp;
use crate::builtin::community::Sender;
use crate::builtin::group_chat::{GroupModal, GroupUiState};
use crate::builtin::screenshots::steam as screenshots;
use client::{ChatPicture, Command, Event, State as Client};
use egui::{Align, Color32, Context, CornerRadius, Key, Rect, Response, Role, ScrollArea, Sense, Shape, Stroke, Ui, UiBuilder, ViewportId, WidgetInfo, pos2, vec2};
use extensions::Action;
use i18n::t;
use model::{ChatGroup, ChatRight, ChatRole, ChatRoomChannel, GroupChange, GroupChatId, GroupInviteRef, Persona, SteamId, steam_id_to_account};
use std::collections::{HashMap, HashSet};
use ui::steam_style::{self as s, Look, hex};
use ui::widgets as w;

const SIZE: [f32; 2] = [842.0, 600.0];
const SQUARE: CornerRadius = CornerRadius::ZERO;
/// Rows of channels, links and people.
const ROW: Color32 = hex(0x383d45);
/// The word at the right end of a row, and the same under the pointer.
const AT_END: [Color32; 2] = [hex(0x777777), hex(0xcccccc)];
/// The titles over fields, and longer texts.
const SOFT: Color32 = hex(0xacb2b8);
/// Texts that have no color of their own.
const GREY: Color32 = hex(0x969696);
/// How long something that was changed shows its new value without an answer, in seconds.
const WAIT: f64 = 4.0;
/// How long a picture may take, in seconds.
const UPLOAD: f64 = 120.0;
/// How long Steam may take to make a link and to send the list with it, in seconds.
const LINK: f64 = 60.0;
/// The number before that of a community group in its long form.
const CLANS: u64 = 103_582_791_429_521_408;
/// Steam's end of a link that does not end.
const NEVER: u32 = 2_145_916_800;

#[derive(Clone, Copy, Default, PartialEq, Eq, Hash, Debug)]
enum Page {
    #[default]
    General,
    Channels,
    Roles,
    Links,
    Invited,
    Bans,
    /// Of a chat without a name: giving it one keeps it.
    Save,
    Leave,
}

impl Page {
    fn title(self) -> &'static str {
        match self {
            Page::General => t!("General"),
            Page::Channels => t!("Channels|steam"),
            Page::Roles => t!("Permissions|group"),
            Page::Links => t!("Invite Links|steam"),
            Page::Invited => t!("Invited Accounts"),
            Page::Bans => t!("Bans|group"),
            Page::Save => t!("Save Group Chat"),
            Page::Leave => t!("Leave Group Chat"),
        }
    }
}

fn pages(g: &ChatGroup) -> &'static [Page] {
    if g.is_saved() { &[Page::General, Page::Channels, Page::Roles, Page::Links, Page::Invited, Page::Bans] } else { &[Page::Save, Page::Links, Page::Leave] }
}

/// What this view remembers between frames.
#[derive(Default)]
pub struct State {
    /// The group whose settings are open.
    group: Option<GroupChatId>,
    view: View,
    /// The window was asked for: it comes to the front, also when it is open.
    asked: bool,
    seen: bool,
}

#[derive(Default)]
struct View {
    page: Page,
    /// The role that is open on the page of the roles.
    role: Option<u64>,
    name: Field,
    tagline: Field,
    role_name: Field,
    /// The name for a chat that has none, until it is sent.
    draft: String,
    /// The question over the window.
    ask: GroupUiState,
    /// The lists that Steam was asked for.
    loaded: HashSet<Page>,
    /// Rights that were switched: what they are to be, and when that was.
    switched: HashMap<(u64, ChatRight), (bool, f64)>,
    /// When a new link was asked for, and the last one that Steam made here.
    making: Option<f64>,
    link: Option<String>,
    /// When a picture went out. Without a connection nothing answers.
    uploads: Option<f64>,
    /// Who is on the page, with their places: they have a menu.
    people: Vec<(Persona, Response)>,
}

/// A text that is saved when its field is left, as in Steam.
#[derive(Default)]
struct Field {
    typed: Option<String>,
    /// What was saved last, until Steam says it too.
    sent: Option<(String, f64)>,
}

impl Field {
    /// Shows `now` to change. Returns the new text once the field is left.
    fn show(&mut self, ui: &mut Ui, title: &str, now: &str, may_be_empty: bool) -> Option<String> {
        if !title.is_empty() {
            s::field_title(ui, title);
        }
        let time = ui.input(|i| i.time);
        self.sent.take_if(|(text, since)| text == now || time > *since + WAIT);
        let shown = self.typed.as_ref().or(self.sent.as_ref().map(|s| &s.0)).map_or(now, |t| t);
        let mut text = shown.to_owned();
        let field = s::input(ui, &mut text, "", ui.available_width(), false);
        if field.has_focus() {
            self.typed = Some(text);
            return None;
        }
        self.typed.take()?;
        let text = text.trim();
        if text == now || text.is_empty() && !may_be_empty || ui.input(|i| i.key_pressed(Key::Escape)) {
            return None;
        }
        self.sent = Some((text.to_owned(), time));
        Some(text.to_owned())
    }
}

fn window_id() -> ViewportId {
    ViewportId::from_hash_of("group-settings-window")
}

fn title_of() -> &'static str {
    t!("Group Settings|steam")
}

/// Opens the settings that a window with chats asks for with its dialog.
pub fn take(state: &mut State, ctx: &Context, asked: &mut GroupUiState) {
    if let Some(GroupModal::GroupSettings { group_id, .. }) = asked.modal {
        asked.modal = None;
        if state.group != Some(group_id) {
            state.group = Some(group_id);
            state.view = View::default();
        }
        state.asked = true;
        ctx.request_repaint_of(ViewportId::ROOT);
    }
}

/// Called on every frame, see [`super::windows`].
pub fn show(app: &mut SteamApp, ctx: &Context, actions: &mut Vec<Action>) {
    let own = &mut app.steam.group_settings;
    let Some(group) = own.group else { return };
    let title = title_of();
    // Friends can be closed by Family View while the window is open.
    let mut stays = app.state.chat_groups.contains_key(&group) && !app.state.closed(model::parental::Feature::Friends);
    if std::mem::take(&mut own.asked) && own.seen && stays && window::raise(ctx, app.tray.wayland(), window_id(), title) {
        return;
    }
    let mut view = std::mem::take(&mut own.view);
    if stays {
        let mut wanted = true;
        let open = window::dialog(ctx, window_id(), title, SIZE, |ui| {
            wanted &= draw(ui, &app.state, &app.client, group, &mut view);
            let mut asked = Vec::new();
            list::with_cx(app, actions, &mut asked, |cx| {
                for (p, resp) in view.people.drain(..) {
                    menu::person_in_chat(&resp, cx, &p, false, None, |_, _| {});
                }
            });
            list::finish(app, ui.ctx(), asked, actions);
            friends_dialogs::show(app, ui.ctx());
        });
        stays = open && wanted;
    }
    let own = &mut app.steam.group_settings;
    if stays {
        (own.view, own.seen) = (view, true);
    } else {
        window::closed(ctx, window_id());
        *own = State::default();
    }
}

/// Steam's answer to a change. The window tells why one was refused. When it is
/// closed, the window with the chats does, or else a pop-up.
pub fn answered(app: &mut SteamApp, ctx: &Context, now: f64, e: &Event) {
    let (Event::GroupChanged { group_id, .. } | Event::GroupPictureSet { group_id, .. } | Event::GroupLinkMade { group_id, .. }) = e else { return };
    let own = &mut app.steam.group_settings;
    let open = own.group == Some(*group_id);
    let mut nobody = View::default();
    let Some(why) = hear(if open { &mut own.view } else { &mut nobody }, e) else { return };
    if !open && !chat::tell(app, ctx, t!("Error|steam"), &why) {
        app.toast(now, t!("Something went wrong"), why);
    }
}

/// Takes such an answer into the window. Returns why Steam refused.
fn hear(view: &mut View, e: &Event) -> Option<String> {
    let refused = match e {
        Event::GroupChanged { result, .. } => result.as_ref().err(),
        Event::GroupPictureSet { result, .. } => {
            view.uploads = None;
            result.as_ref().err()
        }
        Event::GroupLinkMade { result, .. } => {
            view.making = None;
            if let Ok(code) = result {
                view.link = Some(code.clone());
            }
            result.as_ref().err()
        }
        _ => None,
    };
    let why = i18n::tr_dyn(refused?);
    view.switched.clear();
    view.ask.modal = Some(refusal(why.clone()));
    Some(why)
}

fn refusal(text: String) -> GroupModal {
    GroupModal::Notice { title: t!("Error|steam").into(), text }
}

/// One frame of the window. False once it is to be closed.
fn draw(ui: &mut Ui, state: &Client, client: &impl Sender, group: GroupChatId, view: &mut View) -> bool {
    let Some(g) = state.chat_groups.get(&group) else { return false };
    let me = steam_id_to_account(state.steam_id);
    let pages = pages(g);
    if !pages.contains(&view.page) {
        (view.page, view.role) = (pages[0], None);
    }
    // Escape closes what is in front: a question, a list, or else the window.
    let alone = view.ask.modal.is_none() && !egui::Popup::is_any_open(ui.ctx());
    let all = ui.max_rect();
    // The list is as wide as its longest line.
    let wide = |text: &str, font| ui.painter().layout_no_wrap(text.to_uppercase(), font, SOFT).size().x.ceil();
    let small = || s::font_light(13.0);
    let widest = pages.iter().map(|p| wide(p.title(), w::font(15.0))).fold(wide(title_of(), small()).max(26.0 + wide(t!("Leave Group Chat"), small())), f32::max);
    let (nav, page) = all.split_left_right_at_x(all.left() + widest.clamp(140.0, 220.0) + 48.0);
    let next = navigation(ui, state, g, pages, view, nav);

    let p = ui.painter();
    p.rect_filled(page, SQUARE, s::DIALOG);
    let reach = page.size().length() * 0.6;
    let light = Color32::from_rgba_unmultiplied(0x4a, 0x51, 0x5c, 0x66);
    p.add(s::shaded(page, 16, 16, 0.0, |at| light.gamma_multiply((1.0 - (at - page.min).length() / reach).max(0.0))));

    let key = (view.page, view.role);
    let inside = Rect::from_min_max(page.min + vec2(24.0, 32.0), page.max - vec2(10.0, 0.0));
    let mut inner = ui.new_child(UiBuilder::new().id_salt(("group-page", key)).max_rect(inside));
    inner.set_clip_rect(inside.expand2(vec2(8.0, 0.0)).intersect(page).intersect(ui.clip_rect()));
    inner.spacing_mut().item_spacing.y = 0.0;
    // The title of the roles goes away with their page.
    if view.page != Page::Roles {
        title(&mut inner, view.page.title());
    }
    let area = ScrollArea::vertical().id_salt(key).auto_shrink(false);
    w::page_scroll(&inner, area).show(&mut inner, |ui| {
        // The place of the scroll bar stays free, also without one.
        ui.set_max_width(inside.width() - 14.0);
        match view.page {
            Page::General => general(ui, state, client, g, me, view),
            Page::Channels => channels(ui, client, g, me, view),
            Page::Roles => match view.role.and_then(|r| g.role(r)) {
                Some(role) => one_role(ui, client, g, me, role, view),
                None => {
                    view.role = None;
                    title(ui, Page::Roles.title());
                    roles(ui, client, g, me, view);
                }
            },
            Page::Links => links(ui, state, client, g, me, view),
            Page::Invited => invited(ui, state, client, g, me, view),
            Page::Bans => bans(ui, state, client, g, me, view),
            Page::Save => save(ui, client, g, view),
            Page::Leave => {
                body(ui, t!("Leave this group chat?"), 16.0);
                if button_below(ui, t!("Leave|steam"), Look::Grey, true, ui.available_width(), 0.0) {
                    ask_leave(state, g, view);
                }
            }
        }
        ui.add_space(24.0);
    });
    // Only now: a field of the page that is left has just given its text away.
    if let Some(next) = next {
        (view.page, view.role) = (next, None);
        (view.name.typed, view.tagline.typed) = (None, None);
        ui.ctx().request_repaint();
    }
    group_dialogs::show(ui.ctx(), state, client, &mut view.ask);
    !(alone && ui.input(|i| i.key_pressed(Key::Escape)))
}

/// The list of the pages, and the way out of the group under it. Returns the page that was clicked.
fn navigation(ui: &mut Ui, state: &Client, g: &ChatGroup, pages: &[Page], view: &mut View, nav: Rect) -> Option<Page> {
    let mut next = None;
    ui.painter().rect_filled(nav, SQUARE, hex(0x2a2d34));
    let left = nav.left() + 24.0;
    let heading = cut(ui, &title_of().to_uppercase(), s::font_light(13.0), nav.width() - 40.0);
    s::galley(ui.painter(), pos2(left, nav.top() + 44.0), Align::Min, heading, hex(0x4297f8));
    let mut top = nav.top() + 72.0;
    for page in pages {
        let name = page.title();
        let words = wrapped(ui, &name.to_uppercase(), w::font(15.0), 0.0, 18.0, nav.width() - 47.0);
        let row = Rect::from_min_size(pos2(left, top), vec2(nav.width() - 32.0, words.size().y));
        let resp = spot(ui, name, row.expand2(vec2(0.0, 5.0)), name);
        let on = view.page == *page;
        resp.widget_info(|| WidgetInfo::selected(Role::Tab, true, on, name));
        let color = if on { Color32::WHITE } else { w::mix(hex(0x7e7e7e), hex(0xcccccc), over(ui, &resp)) };
        s::galley(ui.painter(), row.left_top() + vec2(0.0, 9.0), Align::Min, words, color);
        s::focus(ui, &resp, row.expand2(vec2(4.0, 3.0)), 2);
        if hand(resp).clicked() {
            next = Some(*page);
        }
        top = row.bottom() + 10.0;
    }
    let mut job = egui::text::LayoutJob::simple(t!("Leave Group Chat").to_uppercase(), s::font_light(13.0), Color32::PLACEHOLDER, nav.right() - 24.0 - left - 26.0 + 1.0);
    job.wrap.max_rows = 3;
    let words = ui.painter().layout_job(job);
    let foot = Rect::from_min_max(pos2(left - 10.0, nav.bottom() - 58.0), pos2(nav.right() - 8.0, nav.bottom() - 22.0));
    let resp = spot(ui, "leave", foot, t!("Leave Group Chat"));
    let k = over(ui, &resp);
    let color = w::mix(hex(0xc44848), hex(0xfd4525), k);
    let door = Rect::from_center_size(foot.left_center() + vec2(18.0, 0.0), vec2(24.0, 24.0));
    glyphs::paint(ui, door, glyphs::DOOR, color);
    glyphs::paint(ui, door.translate(vec2(-4.0 * k, 0.0)), glyphs::ARROW_OUT, color);
    ui.painter().galley(pos2(foot.left() + 36.0, foot.center().y - words.size().y / 2.0), words, color);
    s::focus(ui, &resp, foot, 2);
    if hand(resp).clicked() {
        ask_leave(state, g, view);
    }
    next
}

fn ask_leave(state: &Client, g: &ChatGroup, view: &mut View) {
    view.ask.modal = Some(GroupModal::ConfirmLeave { group_id: g.id, name: state.group_display_name(g) });
}

/// A text in lines of `high` points. `spacing` lies between the letters.
fn wrapped(ui: &Ui, text: &str, font: egui::FontId, spacing: f32, high: f32, width: f32) -> std::sync::Arc<egui::Galley> {
    let format = egui::TextFormat { line_height: Some(high), extra_letter_spacing: spacing, ..egui::TextFormat::simple(font, Color32::PLACEHOLDER) };
    let mut job = egui::text::LayoutJob::single_section(text.to_owned(), format);
    job.wrap.max_width = width;
    ui.painter().layout_job(job)
}

/// The title of a page.
fn title(ui: &mut Ui, text: &str) {
    let words = wrapped(ui, &text.to_uppercase(), s::font_light(32.0), 2.0, 36.0, ui.available_width() - 14.0);
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), words.size().y), Sense::hover());
    s::galley(ui.painter(), rect.left_top() + vec2(0.0, 18.0), Align::Min, words, Color32::WHITE);
    ui.add_space(12.0);
}

/// Says that a page is only to read.
fn locked(ui: &mut Ui, text: &str) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 18.0), Sense::hover());
    let color = hex(0x52b8e0);
    glyphs::paint(ui, Rect::from_center_size(rect.left_center() + vec2(6.5, 0.0), vec2(13.0, 13.0)), glyphs::LOCK, color);
    let words = cut(ui, &text.to_uppercase(), w::font(12.0), rect.width() - 15.0);
    s::galley(ui.painter(), rect.left_center() + vec2(15.0, 0.0), Align::Min, words, color);
}

/// The text at the head of a page, with lines 19 high.
fn body(ui: &mut Ui, text: &str, after: f32) {
    let format = egui::TextFormat { line_height: Some(19.0), ..egui::TextFormat::simple(s::font_light(16.0), SOFT) };
    ui.add(egui::Label::new(egui::text::LayoutJob::single_section(text.to_owned(), format)).wrap());
    ui.add_space(after);
}

/// A button at `at`. Everything in these windows that has no weight of its own
/// is light, also the words on the buttons. `about` tells the button from
/// others with the same words.
fn button(ui: &Ui, about: impl std::hash::Hash + std::fmt::Debug, label: &str, glyph: Option<glyphs::Glyph>, look: Look, on: bool, at: Rect) -> bool {
    let resp = ui.interact(at, ui.scope_id().with(("button", label, about)), if on { Sense::click() } else { Sense::hover() });
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, on, label));
    let (k, down) = (if on { over(ui, &resp) } else { 0.0 }, resp.is_pointer_button_down_on());
    let p = ui.painter();
    match look {
        _ if !on => _ = p.rect_filled(at, 2, Color32::from_rgba_unmultiplied(0x3d, 0x43, 0x4d, 0x59)),
        Look::Blue => s::sliding(p, at, hex(0x47bfff), hex(0x1a44c2), if down { 0.4 } else { 0.25 * (1.0 - k) }, CornerRadius::same(2)),
        Look::Red => w::gradient(p, at, w::mix(hex(0xb14040), Color32::WHITE, 0.08 * k), w::mix(hex(0x742a29), Color32::WHITE, 0.08 * k), true),
        _ => _ = p.rect_filled(at, 2, if down { hex(0x393f49) } else { w::mix(s::MENU, hex(0x464d58), k) }),
    }
    let color = if on { w::mix(hex(0xdfe3e6), Color32::WHITE, k) } else { hex(0x464d58) };
    let room = if glyph.is_some() { 26.0 } else { 0.0 };
    let words = cut(ui, label, s::font_light(14.0), at.width() - 12.0 - room);
    let left = at.center().x - (words.size().x + room) / 2.0;
    if let Some(glyph) = glyph {
        glyphs::paint(ui, Rect::from_center_size(pos2(left + 9.0, at.center().y), vec2(18.0, 18.0)), glyph, Color32::WHITE);
    }
    s::galley(ui.painter(), pos2(left + room, at.center().y), Align::Min, words, color);
    s::focus(ui, &resp, at, 2);
    hand(resp).clicked()
}

/// [`button`] of 32 points on the next line, `wide` and as far as `end` from the right.
fn button_below(ui: &mut Ui, label: &str, look: Look, on: bool, wide: f32, end: f32) -> bool {
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 32.0), Sense::hover());
    let right = row.right() - end;
    button(ui, (), label, None, look, on, Rect::from_min_max(pos2(right - wide, row.top()), pos2(right, row.bottom())))
}

/// A line in capitals as over a field, without its space. Returns where it is.
fn label(ui: &Ui, at: egui::Pos2, align: Align, text: &str) -> Rect {
    s::line(ui.painter(), at, align, &text.to_uppercase(), s::font_light(13.0), SOFT)
}

/// The line between two parts of a page.
fn bar(ui: &mut Ui, after: f32) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
    group_dialogs::rule(ui.painter(), rect);
    ui.add_space(after);
}

// ---------- general ----------

fn general(ui: &mut Ui, state: &Client, client: &impl Sender, g: &ChatGroup, me: u32, view: &mut View) {
    let may = g.effective_permissions(me).has(ChatRight::Details);
    if !may {
        locked(ui, t!("With your permissions you can't change anything here"));
    }
    let all = ui.available_rect_before_wrap();
    let mut left = ui.new_child(UiBuilder::new().id_salt("picture").max_rect(Rect::from_min_size(all.min + vec2(4.0, 0.0), vec2(162.0, 260.0))));
    picture(&mut left, client, g, may, view);
    let mut right = ui.new_child(UiBuilder::new().id_salt("names").max_rect(all.with_min_x(all.left() + 196.0)));
    details(&mut right, state, client, g, may, view);
    let high = left.min_rect().bottom().max(right.min_rect().bottom()) - all.top();
    ui.allocate_exact_size(vec2(all.width(), high), Sense::hover());
}

fn picture(ui: &mut Ui, client: &impl Sender, g: &ChatGroup, may: bool, view: &mut View) {
    s::field_title(ui, t!("Icon|group"));
    let (rect, resp) = ui.allocate_exact_size(vec2(162.0, 172.0), Sense::hover());
    let k = over(ui, &resp);
    let round = Rect::from_min_size(rect.min + vec2(6.0, 6.0), vec2(149.0, 149.0)).expand(3.7 * k);
    let radius = CornerRadius::same((round.width() / 2.0) as u8);
    ui.painter().add(egui::Shadow { offset: [1, 2], blur: 18, spread: 0, color: Color32::from_black_alpha(77) }.as_shape(round, radius));
    match &g.avatar_url {
        Some(url) if w::paint_cover(ui, round, url, radius) => _ = ui.painter().rect_filled(round, radius, Color32::from_white_alpha((14.0 * k) as u8)),
        Some(_) => _ = ui.painter().rect_filled(round, radius, s::MENU),
        None => {
            ui.painter().rect_filled(round, radius, Color32::from_black_alpha(0x55));
            s::line(ui.painter(), round.center(), Align::Center, &t!("No Icon|group").to_uppercase(), w::font(12.0), hex(0x6a7586));
        }
    }
    let now = ui.input(|i| i.time);
    if view.uploads.is_some_and(|since| now < since + UPLOAD) {
        ui.painter().rect_filled(round, radius, Color32::from_black_alpha(120));
        s::busy_ring(ui, round.center(), 16.0, 3.0);
    } else if may && button_below(ui, if g.avatar_url.is_some() { t!("Change Icon|group") } else { t!("Add Icon|group") }, Look::Grey, true, 162.0, 0.0) {
        // Steam takes these three. shortcut: the window stands still while the desktop's own dialog is open, as elsewhere in Aurora.
        let Some(path) = rfd::FileDialog::new().add_filter(t!("Images").to_string(), &["png", "jpg", "jpeg", "gif"]).pick_file() else { return };
        match ChatPicture::open(&path) {
            Ok(picture) => {
                view.uploads = Some(now);
                client.send(Command::SetGroupPicture { group_id: g.id, picture });
            }
            Err(e) => view.ask.modal = Some(refusal(i18n::tr_dyn(&e))),
        }
    }
}

fn details(ui: &mut Ui, state: &Client, client: &impl Sender, g: &ChatGroup, may: bool, view: &mut View) {
    let still = |ui: &mut Ui, title: &str, text: &str| {
        s::field_title(ui, title);
        s::text(ui, if text.is_empty() { "—" } else { text }, 14.0, 20.0, s::TEXT);
    };
    if may {
        if let Some(name) = view.name.show(ui, t!("Group Chat Name"), &g.name, false) {
            client.send(Command::RenameChatGroup { group_id: g.id, name });
        }
        ui.add_space(16.0);
        if let Some(tagline) = view.tagline.show(ui, t!("Tagline|steam"), &g.tagline, true) {
            // Steam cuts it there, too.
            client.send(Command::SetChatGroupTagline { group_id: g.id, tagline: tagline.chars().take(255).collect() });
        }
    } else {
        still(ui, t!("Group Chat Name"), &g.name);
        ui.add_space(16.0);
        still(ui, t!("Tagline|steam"), &g.tagline);
    }
    // The group of the community says who owns it.
    if g.clan_id != 0 {
        return;
    }
    ui.add_space(16.0);
    if g.owner_id == 0 {
        s::text(ui, t!("No Owner|group"), 14.0, 20.0, SOFT);
        return;
    }
    s::field_title(ui, t!("Group Chat Owner"));
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 44.0), Sense::hover());
    view.people.push(person(ui, state, g.owner_id, rect, true));
}

/// Picture and name of somebody, and with `more` what they do.
fn person(ui: &Ui, state: &Client, id: SteamId, rect: Rect, more: bool) -> (Persona, Response) {
    let p = state.persona(id);
    let resp = ui.interact(rect, ui.scope_id().with(("person", id)), Sense::CLICK);
    let y = rect.center().y;
    let x = list::picture(ui, &p, rect.left(), y, true);
    let tone = list::tone(&p);
    let name = if p.name.is_empty() { cut(ui, &id.to_string(), w::font(13.0), rect.right() - x) } else { list::name_line(ui, &p, w::font(13.0), tone.name, rect.right() - x) };
    s::galley(ui.painter(), pos2(x, if more { y - 6.0 } else { y }), Align::Min, name, tone.name);
    if more {
        let line = cut(ui, &list::state_word(state, &p), w::font(12.0), rect.right() - x);
        s::galley(ui.painter(), pos2(x, y + 10.0), Align::Min, line, tone.line);
    }
    (p, resp)
}

// ---------- channels ----------

fn channels(ui: &mut Ui, client: &impl Sender, g: &ChatGroup, me: u32, view: &mut View) {
    let may = g.effective_permissions(me).has(ChatRight::Channels);
    if may {
        ui.add_space(2.0);
        let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 44.0), Sense::hover());
        let half = (row.width() - 28.0) / 2.0;
        for (n, (label, glyph, voice)) in [(t!("Create new text channel"), glyphs::CHANNEL, false), (t!("Create new voice channel|group"), glyphs::SPEAKER, true)].into_iter().enumerate() {
            let at = Rect::from_min_size(pos2(row.left() + n as f32 * (half + 28.0), row.top()), vec2(half, 44.0));
            if button(ui, (), label, Some(glyph), Look::Grey, true, at) {
                view.ask.modal = Some(GroupModal::CreateChannel { group_id: g.id, name: String::new(), allow_voice: voice });
            }
        }
        ui.add_space(10.0);
    } else {
        locked(ui, t!("With your permissions you can't change anything here"));
        ui.add_space(8.0);
    }
    let mut rooms: Vec<&ChatRoomChannel> = g.rooms.iter().collect();
    rooms.sort_by_key(|r| (r.sort_order, r.id));
    for (voice, title) in [(false, t!("Text Channels|steam")), (true, t!("Voice channels|steam"))] {
        let some: Vec<_> = rooms.iter().filter(|r| r.voice_allowed == voice).collect();
        if some.is_empty() {
            continue;
        }
        if voice {
            ui.add_space(32.0);
        }
        s::field_title(ui, title);
        bar(ui, 16.0);
        for (n, room) in some.iter().enumerate() {
            let home = |r: &ChatRoomChannel| r.id == g.default_chat_id;
            // The home channel stays the first one.
            let before = n.checked_sub(1).map(|b| some[b]).filter(|b| may && !home(room) && !home(b));
            let after = some.get(n + 1).filter(|_| may && !home(room));
            let (up, delete) = channel(ui, room, home(room), may, (before.is_some(), after.is_some()));
            let change = match up {
                Some(true) => before.map(|b| GroupChange::MoveChannel { chat_id: b.id, after: room.id }),
                Some(false) => after.map(|a| GroupChange::MoveChannel { chat_id: room.id, after: a.id }),
                None => None,
            };
            if let Some(change) = change {
                client.send(Command::ChangeGroup { group_id: g.id, change });
            }
            if delete {
                view.ask.modal = Some(GroupModal::ConfirmDeleteChannel { group_id: g.id, chat_id: room.id });
            }
        }
    }
}

/// One channel. Returns where it is to go, up or down, and whether to delete it.
fn channel(ui: &mut Ui, room: &ChatRoomChannel, home: bool, may: bool, moves: (bool, bool)) -> (Option<bool>, bool) {
    let (all, _) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::hover());
    let arrows = moves.0 || moves.1;
    let row = Rect::from_min_max(all.min + vec2(0.0, 2.0), pos2(all.right() - if arrows { 28.0 } else { 0.0 }, all.top() + 34.0));
    ui.painter().rect_filled(row, 2, ROW);
    let y = row.center().y;
    let soft = hex(0xb9bcbd);
    glyphs::paint(ui, Rect::from_center_size(pos2(row.left() + 20.0, y), vec2(18.0, 18.0)), if room.voice_allowed { glyphs::SPEAKER } else { glyphs::CHANNEL }, soft);
    let mut delete = false;
    let mut end = row.right() - 10.0;
    if home {
        // In the middle of the last two fifths.
        let at = s::line(ui.painter(), pos2(row.left() + 8.0 + 0.8 * (row.width() - 16.0), y), Align::Center, t!("Home channel"), s::font_light(14.0), soft);
        end = at.left();
    } else if may {
        let word = ui.painter().layout_no_wrap(t!("Delete|steam").to_uppercase(), s::font_light(14.0), Color32::PLACEHOLDER);
        let at = Rect::from_min_max(pos2(row.right() - 26.0 - word.size().x, row.top()), pos2(row.right() - 10.0, row.bottom()));
        let resp = ui.interact(at, ui.scope_id().with(("delete", room.id)), Sense::click());
        resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, format!("{} {}", t!("Delete|steam"), room.name)));
        s::galley(ui.painter(), pos2(at.left() + 8.0, y), Align::Min, word, w::mix(AT_END[0], AT_END[1], over(ui, &resp)));
        s::focus(ui, &resp, at.shrink2(vec2(0.0, 4.0)), 2);
        delete = hand(resp).clicked();
        end = at.left();
    }
    let left = row.left() + 32.0;
    // Steam calls it that whatever its name is.
    let name = if home { t!("Home|channel") } else { &room.name };
    let format = egui::TextFormat { italics: home, ..egui::TextFormat::simple(if home { w::font_bold(14.0) } else { s::font_light(14.0) }, soft) };
    let words = s::cut_job(ui.painter(), egui::text::LayoutJob::single_section(name.to_owned(), format), end - left - 6.0);
    s::galley(ui.painter(), pos2(left, y), Align::Min, words, soft);
    let up = arrows.then(|| order(ui, room.id, Rect::from_min_size(pos2(row.right(), all.top()), vec2(28.0, 34.0)), &room.name, moves)).flatten();
    (up, delete)
}

/// The two small arrows that move a row. `can`: up and down.
fn order(ui: &Ui, id: u64, at: Rect, name: &str, can: (bool, bool)) -> Option<bool> {
    let mut out = None;
    for (up, on, top) in [(true, can.0, 2.0), (false, can.1, 19.0)] {
        let rect = Rect::from_min_size(at.min + vec2(2.0, top), vec2(24.0, 15.0));
        if !on {
            ui.painter().rect_filled(rect, 2, s::MENU.gamma_multiply(0.4));
            continue;
        }
        let resp = ui.interact(rect, ui.scope_id().with(("order", id, up)), Sense::click());
        resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, format!("{} {name}", if up { t!("Move up") } else { t!("Move down") })));
        let lit = resp.hovered();
        ui.painter().rect_filled(rect, 2, if resp.is_pointer_button_down_on() { hex(0x22252b) } else if lit { hex(0x464d58) } else { s::MENU });
        // A flat triangle, off the middle towards its side.
        let (c, y) = if up { (rect.center() - vec2(0.0, 2.0), -2.25) } else { (rect.center() + vec2(0.0, 1.0), 2.25) };
        let points = vec![c + vec2(-6.25, -y), c + vec2(6.25, -y), c + vec2(0.0, y)];
        ui.painter().add(Shape::convex_polygon(points, if lit { Color32::WHITE } else { hex(0x888888) }, Stroke::NONE));
        s::focus(ui, &resp, rect, 2);
        if hand(resp).clicked() {
            out = Some(up);
        }
    }
    out
}

// ---------- roles ----------

/// The name of a role. Steam has names of its own for those that every group has.
pub(super) fn role_name(g: &ChatGroup, role: &ChatRole) -> String {
    match role.name.strip_prefix("#ChatRoomRole_") {
        _ if role.role_id == g.default_role_id && g.clan_id == 0 => t!("Everyone|group").into(),
        Some("Owner") => t!("Owner|group").into(),
        Some("Officer") => t!("Officers|group").into(),
        Some("Moderator") => t!("Moderators|group").into(),
        Some("Guest") => t!("Guests|group").into(),
        Some("Member") => t!("Everyone|group").into(),
        Some(other) => other.into(),
        None => role.name.clone(),
    }
}

/// What stands over the list. `edits`: I may change some of the roles, but not all.
fn about(edits: bool, gives: bool) -> &'static str {
    if edits {
        t!("You can edit the role of anyone below your highest assigned role. To assign roles, right-click a member in the list of the group's members and tick the roles under \"Edit Roles\". You can assign more than one role per person.")
    } else if gives {
        t!("To assign roles, right-click a member in the list of the group's members and tick the roles under \"Edit Roles\". You can assign more than one role per person.")
    } else {
        t!("The owner of the group makes these roles and hands them out. Members with the owner's permission can do so too.")
    }
}

fn roles(ui: &mut Ui, client: &impl Sender, g: &ChatGroup, me: u32, view: &mut View) {
    let perms = g.effective_permissions(me);
    let (owner, clan) = (g.is_owner(me), g.clan_id != 0);
    let order_of = g.sorted_roles();
    let edits = order_of.iter().any(|r| g.may_edit_role(me, r.role_id));
    let direct = g.direct_messages_allowed;
    if group_dialogs::tick_line(ui, t!("Members of the group may write to you directly"), direct) {
        client.send(Command::ChangeGroup { group_id: g.id, change: GroupChange::AllowDirectMessages(!direct) });
    }
    ui.add_space(10.0);
    if !owner && !edits {
        locked(ui, t!("You can look at the roles, but not change them"));
        ui.add_space(4.0);
    }
    if clan {
        let page = t!("Manage Members Page");
        let text = t!("Set here what each role of the group may do in the chat. Who has which role is decided on the group's {page}.", page = page);
        if group_dialogs::text_with_link(ui, &text, page, s::font_light(16.0), SOFT) {
            crate::links::open_http(&format!("https://steamcommunity.com/gid/{}/membersManage", CLANS + g.clan_id as u64));
        }
        ui.add_space(32.0);
    } else {
        body(ui, about(edits && !owner, owner || perms.has(ChatRight::AssignRoles)), 32.0);
    }
    let (head, _) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::hover());
    let y = head.bottom() - 9.5;
    label(ui, pos2(head.left(), y), Align::Min, t!("Roles|group"));
    let (glyph, key) = if owner { (glyphs::CROWN, t!("This group chat belongs to you")) } else { (glyphs::DONE, t!("marks the roles that you have")) };
    let words = label(ui, pos2(head.right(), y), Align::Max, key);
    glyphs::paint(ui, Rect::from_center_size(pos2(words.left() - 14.0, y), vec2(14.0, 14.0)), glyph, Color32::WHITE.gamma_multiply(0.5));
    ui.add_space(24.0);

    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::hover());
    let row = Rect::from_min_max(row.min + vec2(0.0, 2.0), row.max - vec2(0.0, 6.0));
    ui.painter().rect_filled(row, 2, hex(0x373d46));
    role_words(ui, row, glyphs::CROWN, true, t!("Owner|group"), t!("Owner has all permissions"), [Color32::WHITE, AT_END[0]]);

    let mine = g.members.iter().find(|m| m.account_id == me).map_or(&g.my_role_ids, |m| &m.role_ids);
    for role in &order_of {
        let id = role.role_id;
        // What Steam did not describe has nothing to show.
        if g.rights(id).is_none() {
            continue;
        }
        let name = role_name(g, role);
        let moves = g.may_move_role(me, id);
        let arrows = moves.0 || moves.1;
        let (all, _) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::hover());
        let rect = Rect::from_min_max(all.min + vec2(0.0, 2.0), pos2(all.right() - if arrows { 28.0 } else { 0.0 }, all.top() + 34.0));
        let resp = ui.interact(rect, ui.scope_id().with(("role", id)), Sense::click());
        let word = if g.may_edit_role(me, id) { t!("Edit|role") } else { t!("View|role") };
        resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, format!("{word} {name}")));
        let k = over(ui, &resp);
        ui.painter().rect_filled(rect, 2, if resp.is_pointer_button_down_on() { hex(0x393f49) } else { w::mix(s::MENU, hex(0x464d58), k) });
        let has = !owner && (id == g.default_role_id || mine.contains(&id));
        role_words(ui, rect, glyphs::DONE, has, &name, word, [w::mix(hex(0xdfe3e6), Color32::WHITE, k), w::mix(AT_END[0], AT_END[1], k)]);
        s::focus(ui, &resp, rect, 2);
        if hand(resp).clicked() {
            (view.role, view.role_name) = (Some(id), Field::default());
        }
        if arrows && let Some(up) = order(ui, id, Rect::from_min_size(pos2(rect.right(), all.top()), vec2(28.0, 34.0)), &name, moves) {
            let ordinal = if up { role.ordinal.saturating_sub(1) } else { role.ordinal + 1 };
            client.send(Command::ChangeGroup { group_id: g.id, change: GroupChange::MoveRole { role: id, ordinal } });
        }
    }
    if !clan && perms.has(ChatRight::EditRoles) {
        ui.add_space(12.0);
        if button_below(ui, t!("Add New Role"), Look::Blue, true, 264.0, 14.0) {
            view.ask.modal = Some(GroupModal::CreateRole { group_id: g.id, name: String::new() });
        }
    }
}

/// The glyph, the name and the word at the end of a row for a role.
fn role_words(ui: &Ui, row: Rect, glyph: glyphs::Glyph, marked: bool, name: &str, end: &str, colors: [Color32; 2]) {
    let y = row.center().y;
    if marked {
        glyphs::paint(ui, Rect::from_center_size(pos2(row.left() + 20.0, y), vec2(14.0, 14.0)), glyph, Color32::WHITE.gamma_multiply(0.5));
    }
    let end = s::line(ui.painter(), pos2(row.right() - 12.0, y), Align::Max, &end.to_uppercase(), s::font_light(14.0), colors[1]);
    let words = cut(ui, name, s::font_light(14.0), end.left() - row.left() - 46.0);
    s::galley(ui.painter(), pos2(row.left() + 34.0, y), Align::Min, words, colors[0]);
}

/// What one role may do.
fn one_role(ui: &mut Ui, client: &impl Sender, g: &ChatGroup, me: u32, role: &ChatRole, view: &mut View) {
    let id = role.role_id;
    let may = g.may_edit_role(me, id);
    let everybody = id == g.default_role_id;
    ui.add_space(4.0);
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 16.0), Sense::hover());
    let blue = hex(0x4297f8);
    let words = ui.painter().layout_no_wrap(t!("Back to Permissions").to_uppercase(), s::font_light(13.0), blue);
    let at = row.with_max_x(row.left() + 14.0 + words.size().x);
    let back = spot(ui, "back", at, t!("Back to Permissions"));
    let c = at.left_center() + vec2(5.0, 0.0);
    ui.painter().line(vec![c + vec2(2.5, -4.5), c + vec2(-2.0, 0.0), c + vec2(2.5, 4.5)], Stroke::new(1.5, blue));
    s::galley(ui.painter(), at.left_center() + vec2(14.0, 0.0), Align::Min, words, blue);
    s::focus(ui, &back, at.expand(2.0), 2);
    if hand(back).clicked() {
        view.role = None;
    }
    ui.add_space(12.0);
    if !may {
        locked(ui, t!("With your permissions you can't change anything here"));
    }
    if may && !everybody && g.clan_id == 0 {
        // Here the field stands right under its title.
        let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), 19.0), Sense::hover());
        label(ui, line.left_center(), Align::Min, t!("Role Name"));
        if let Some(name) = view.role_name.show(ui, "", &role.name, false) {
            client.send(Command::ChangeGroup { group_id: g.id, change: GroupChange::RenameRole { role: id, name } });
        }
    } else {
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::hover());
        let words = cut(ui, &role_name(g, role).to_uppercase(), w::font(23.0), rect.width());
        s::galley(ui.painter(), pos2(rect.left(), rect.bottom() - 14.0), Align::Min, words, hex(0xdfe3e6));
    }
    ui.add_space(24.0);

    let groups: [(&str, &[(ChatRight, &str)]); 3] = [
        (t!("General Settings|group"), &[
            (ChatRight::Chat, t!("Send Messages|right")),
            (ChatRight::MentionAll, t!("Use @all and @online to reach everyone")),
            (ChatRight::Broadcast, t!("Link and Unlink Broadcasts")),
        ]),
        (t!("Members & Roles"), &[
            (ChatRight::Kick, t!("Kick Members")),
            (ChatRight::Ban, t!("Ban Members")),
            (ChatRight::Invite, t!("Invite New Members")),
            (ChatRight::EditRoles, t!("Edit Roles|right")),
            (ChatRight::AssignRoles, t!("Assign Roles")),
        ]),
        (t!("Chat Room Management"), &[
            (ChatRight::Details, t!("Change Group Name / Tagline / Avatar")),
            (ChatRight::Channels, t!("Create and Delete Channels")),
        ]),
    ];
    let Some(rights) = g.rights(id) else { return };
    let now = ui.input(|i| i.time);
    for (title, some) in groups {
        s::field_title(ui, title);
        for (right, label) in some.iter().copied() {
            // A community group gives its roles on its own page.
            if right == ChatRight::AssignRoles && g.clan_id != 0 {
                continue;
            }
            let key = (id, right);
            let is = rights.has(right);
            view.switched.retain(|k, (on, since)| *k != key || *on != is && now < *since + WAIT);
            let shown = view.switched.get(&key).map_or(is, |s| s.0);
            // Everybody can neither change roles nor give them.
            let free = may && !(everybody && matches!(right, ChatRight::EditRoles | ChatRight::AssignRoles));
            if right_row(ui, label, shown, free) {
                view.switched.insert(key, (!shown, now));
                client.send(Command::ChangeGroup { group_id: g.id, change: GroupChange::SetRight { role: id, right, on: !shown } });
            }
        }
        ui.add_space(24.0);
    }
    if may && !everybody && g.clan_id == 0 {
        ui.add_space(18.0);
        if button_below(ui, t!("Delete Role"), Look::Red, true, ui.available_width(), 0.0) {
            view.ask.modal = Some(GroupModal::ConfirmDeleteRole { group_id: g.id, role: id, name: role.name.clone() });
        }
    }
}

/// A right with its switch. True on a click. A long label takes two lines.
/// Where one may not change it, both are dim.
fn right_row(ui: &mut Ui, label: &str, on: bool, may: bool) -> bool {
    let text = hex(0xdfe3e6);
    let format = egui::TextFormat { line_height: Some(18.0), ..egui::TextFormat::simple(s::font_light(14.0), text) };
    let mut job = egui::text::LayoutJob::single_section(label.to_owned(), format);
    job.wrap.max_width = ui.available_width() - 72.0;
    let words = ui.painter().layout_job(job);
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), words.size().y + 24.0), Sense::hover());
    ui.add_space(12.0);
    ui.painter().rect_filled(rect, 3, Color32::from_rgba_unmultiplied(0x3b, 0x3f, 0x48, 0x80));
    let mut shape = egui::epaint::TextShape::new(pos2(rect.left() + 12.0, rect.center().y - words.size().y / 2.0), words, text);
    shape.override_text_color = (!may).then(|| text.gamma_multiply(0.3));
    ui.painter().add(shape);

    let at = Rect::from_min_size(pos2(rect.right() - 52.0, rect.center().y - 8.0), vec2(40.0, 16.0));
    let id = ui.scope_id().with(("right", label));
    let resp = ui.interact(at, id, if may { Sense::click() } else { Sense::hover() });
    resp.widget_info(|| WidgetInfo::selected(Role::Switch, may, on, label));
    let k = ui.ctx().animate_bool_with_time(id, on, 0.2);
    let dim = |color: Color32| if may { color } else { color.gamma_multiply(0.6) };
    let p = ui.painter();
    let rail = Rect::from_min_size(at.min + vec2(8.0 / 3.0, 8.0 / 3.0), vec2(36.0, 32.0 / 3.0));
    p.rect_filled(rail, 5, dim(hex(0x26292e)));
    p.rect_filled(rail.with_max_x(rail.left() + rail.width() * k), 5, dim(hex(0x2d5a81)));
    let knob = Rect::from_center_size(pos2(at.left() + 8.0 + 76.0 / 3.0 * k, at.center().y), vec2(16.0, 16.0));
    p.add(egui::Shadow { offset: [0, 0], blur: 3, spread: 0, color: dim(Color32::from_black_alpha(0xaa)) }.as_shape(knob, 8));
    if on {
        let (top, bottom) = (dim(hex(0x01c7f9)), dim(hex(0x3066f5)));
        // The gradient has no soft edge, so a circle lies under it.
        p.circle_filled(knob.center(), 8.0, w::mix(top, bottom, 0.5));
        w::gradient_rounded(p, knob.shrink(0.5), top, bottom, false, CornerRadius::same(8));
    } else {
        p.circle_filled(knob.center(), 8.0, dim(hex(0x4b525d)));
    }
    s::focus(ui, &resp, at, 8);
    may && hand(resp).clicked()
}

// ---------- links, invited and banned people ----------

/// Where the parts of a row of a table are: the first one, the date, the button.
fn columns(rect: Rect) -> (Rect, f32, Rect) {
    let button = rect.with_min_x(rect.right() - 130.0);
    let date = button.left() - 175.0;
    (rect.with_max_x(date - 6.0), date, Rect::from_min_max(pos2(button.left() + 5.0, rect.center().y - 16.0), pos2(rect.right() - 10.0, rect.center().y + 16.0)))
}

fn table_head(ui: &mut Ui, first: &str, date: &str) {
    ui.add_space(7.0);
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 20.0), Sense::hover());
    let (_, x, _) = columns(rect);
    for (x, text) in [(rect.left(), first), (x, date)] {
        s::line(ui.painter(), pos2(x, rect.center().y), Align::Min, &text.to_uppercase(), w::font(12.0), GREY);
    }
    ui.add_space(7.0);
}

/// A row of a table about `id`, with a button at its end where there is a `label`.
/// Returns the place of its first part, and whether the button was clicked.
fn table_row(ui: &mut Ui, id: impl std::hash::Hash + std::fmt::Debug, high: f32, date: &str, label: Option<&str>) -> (Rect, bool) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), high), Sense::hover());
    ui.add_space(6.0);
    ui.painter().rect_filled(rect, SQUARE, ROW);
    let (first, x, at) = columns(rect);
    let words = cut(ui, date, s::font_light(14.0), at.left() - x - 4.0);
    s::galley(ui.painter(), pos2(x, rect.center().y), Align::Min, words, GREY);
    (first, label.is_some_and(|label| button(ui, id, label, None, Look::Grey, true, at)))
}

/// A date with the time of day, as Steam's lists have it: "20 déc. 2026, 04:38",
/// or in `numbers`, "20/12/2026 04:38".
fn moment(unix: u32, numbers: bool) -> String {
    use i18n::Lang;
    let at = chat::local(unix as u64).max(0) as u64;
    let lang = i18n::language();
    let day = if numbers { in_numbers(lang, ui::calendar_date(at)) } else { screenshots::date(at, true) };
    let between = if lang == Lang::Chinese || numbers && lang == Lang::French { " " } else { ", " };
    format!("{day}{between}{}", screenshots::clock(at))
}

fn in_numbers(lang: i18n::Lang, (y, m, d): (i64, u32, u32)) -> String {
    use i18n::Lang::*;
    match lang {
        English => format!("{m}/{d}/{y}"),
        French => format!("{d:02}/{m:02}/{y}"),
        Spanish => format!("{d}/{m}/{y}"),
        Russian => format!("{d:02}.{m:02}.{y}"),
        Chinese => format!("{y}/{m}/{d}"),
    }
}

/// Shows that a list is on its way, or that it did not come. The list once it is there.
fn arrived<'a, T>(ui: &mut Ui, list: Option<&'a Result<Vec<T>, String>>, failed: &str, nobody: &str) -> Option<&'a [T]> {
    match list {
        None => {
            let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 80.0), Sense::hover());
            s::busy_ring(ui, rect.center(), 16.0, 3.0);
            None
        }
        Some(Err(_)) => {
            s::text(ui, failed, 14.0, 20.0, SOFT);
            None
        }
        Some(Ok(list)) if list.is_empty() => {
            s::text(ui, nobody, 14.0, 20.0, SOFT);
            None
        }
        Some(Ok(list)) => Some(list),
    }
}

fn links(ui: &mut Ui, state: &Client, client: &impl Sender, g: &ChatGroup, me: u32, view: &mut View) {
    if !g.effective_permissions(me).has(ChatRight::Invite) {
        locked(ui, t!("With your permissions you can't change anything here"));
        s::text(ui, t!("The invite links are hidden: only members who may invite people to this group chat can see them."), 14.0, 20.0, SOFT);
        return;
    }
    if view.loaded.insert(Page::Links) {
        client.send(Command::LoadGroupInviteLinks { group_id: g.id });
    }
    let known = state.group_invite_links.get(&g.id);
    new_link(ui, client, g, known, view);
    ui.add_space(24.0);
    bar(ui, 24.0);
    let Some(list) = arrived(ui, known, t!("The invites could not be loaded"), t!("There are no invites")) else { return };
    table_head(ui, t!("Invite code"), t!("Expiration"));
    let mut list: Vec<_> = list.iter().collect();
    list.sort_by_key(|l| if l.expires == 0 { u32::MAX } else { l.expires });
    for link in list {
        let ends = if link.expires == 0 || link.expires > NEVER { t!("Never|link").to_owned() } else { moment(link.expires, true) };
        let (first, delete) = table_row(ui, &link.code, 43.0, &ends.to_uppercase(), Some(t!("Delete|steam")));
        let field = Rect::from_min_max(first.min + vec2(5.0, 5.0), pos2(first.right() - 24.0, first.bottom() - 5.0));
        read_only(ui, &link.code, field, 6.0, &GroupInviteRef::link_url(&link.code));
        if delete {
            view.ask.modal = Some(GroupModal::ConfirmDeleteLink { group_id: g.id, code: link.code.clone() });
        }
    }
}

/// The newest link that was made here, and how long the next one lasts.
/// Steam makes one as soon as the page opens. Here it takes a click, so that no
/// way into the group is there that nobody asked for.
fn new_link(ui: &mut Ui, client: &impl Sender, g: &ChatGroup, known: Option<&Result<Vec<model::GroupInviteLink>, String>>, view: &mut View) {
    let now = ui.input(|i| i.time);
    let make = |view: &mut View, seconds_valid: u32| {
        view.making = Some(now);
        client.send(Command::CreateGroupInviteLink { group_id: g.id, chat_id: Some(g.default_chat_id).filter(|c| *c != 0), seconds_valid });
    };
    ui.add_space(16.0);
    s::field_title(ui, t!("Send a link|group"));
    let (tray, _) = ui.allocate_exact_size(vec2(ui.available_width(), 48.0), Sense::hover());
    ui.painter().rect_filled(tray, 3, hex(0x434953));
    let live = view.link.as_ref().filter(|code| known.and_then(|r| r.as_ref().ok()).is_none_or(|list| list.iter().any(|l| l.code == **code)));
    let url = live.map(|code| GroupInviteRef::link_url(code));
    let label = if url.is_some() { t!("Copy") } else { t!("Create Invite Link") };
    let wide = (ui.painter().layout_no_wrap(label.to_owned(), s::font_light(14.0), SOFT).size().x + 24.0).ceil().max(178.0);
    let at = Rect::from_min_max(pos2(tray.right() - 8.0 - wide, tray.top() + 8.0), tray.max - vec2(8.0, 8.0));
    let field = Rect::from_min_max(tray.min + vec2(8.0, 7.0), pos2(at.left() - 8.0, tray.bottom() - 7.0));
    let left = view.making.map_or(0.0, |since| since + LINK - now);
    let waits = left > 0.0;
    if waits {
        ui.ctx().request_repaint_after(std::time::Duration::from_secs_f64(left));
    }
    read_only(ui, "new", field, 12.0, url.as_deref().unwrap_or(if waits { t!("Loading...") } else { "" }));
    let clicked = button(ui, (), label, None, Look::Blue, !waits, at);
    match url {
        Some(url) if clicked => ui.ctx().copy_text(url),
        None if clicked => make(view, 86_400),
        _ => {}
    }
    ui.add_space(6.0);
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::hover());
    let drop = Rect::from_min_size(pos2(row.right() - 212.0, row.top()), vec2(204.0, 26.0));
    label_before(ui, drop, t!("Expire this link in:"));
    let resp = spot(ui, "expires", drop, t!("Expire this link in:"));
    let k = over(ui, &resp);
    ui.painter().rect_filled(drop, 3, w::mix(hex(0x2f333b), s::MENU, k));
    let choices = [(3600, t!("One Hour")), (86_400, t!("One Day")), (0, t!("Never|expires"))];
    let ends = known.and_then(|r| r.as_ref().ok()).and_then(|list| list.iter().find(|l| Some(&l.code) == view.link.as_ref())).map(|l| l.expires);
    let left = ends.map(|e| if e == 0 || e > NEVER { 0 } else if e as u64 > super::chat::now() + 3600 { 86_400 } else { 3600 });
    // The button makes one for a day.
    let shown = choices.iter().find(|c| c.0 == left.unwrap_or(86_400)).map_or("", |c| c.1);
    s::line(ui.painter(), drop.center(), Align::Center, shown, s::font_light(16.0), hex(0xdfe3e6));
    s::arrow_down(ui.painter(), drop.right_center() - vec2(13.0, 0.0), s::BLUE);
    s::focus(ui, &resp, drop, 3);
    s::drop_list(&hand(resp), s::List { row: 34.0, ..s::List::SETTINGS }, |ui| {
        for (seconds, label) in choices {
            if s::drop_row(ui, s::List { row: 34.0, ..s::List::SETTINGS }, label, Some(seconds) == left).clicked() {
                make(view, seconds);
                ui.close();
            }
        }
    });
}

fn label_before(ui: &Ui, at: Rect, text: &str) {
    label(ui, pos2(at.left() - 8.0, at.center().y), Align::Max, text);
}

/// A text to select and to copy, `sides` points from the ends of its field. All
/// of it is selected when the field gets the keyboard.
fn read_only(ui: &mut Ui, id: &str, rect: Rect, sides: f32, text: &str) {
    ui.painter().rect(rect, 3, hex(0x30353b), Stroke::new(0.5, Color32::from_rgba_unmultiplied(0x8b, 0x99, 0xaa, 0x66)), egui::StrokeKind::Inside);
    let id = ui.scope_id().with(("link", id));
    let inner = rect.shrink2(vec2(sides, 0.0));
    let mut shown = text;
    let edit = egui::TextEdit::singleline(&mut shown).id(id).font(s::font_light(14.0)).text_color(hex(0xdfe3e6)).frame(egui::Frame::NONE).margin(0).align(egui::Align2::LEFT_CENTER).desired_width(inner.width());
    let resp = ui.new_child(UiBuilder::new().max_rect(inner)).put(inner, edit);
    if resp.gained_focus() && let Some(mut state) = egui::TextEdit::load_state(ui.ctx(), id) {
        let end = egui::text::CCursor::new(text.chars().count());
        state.cursor.set_char_range(Some(egui::text::CCursorRange::two(egui::text::CCursor::new(0), end)));
        state.store(ui.ctx(), id);
    }
}

fn invited(ui: &mut Ui, state: &Client, client: &impl Sender, g: &ChatGroup, me: u32, view: &mut View) {
    let may = g.effective_permissions(me).has(ChatRight::Invite);
    if !may {
        locked(ui, t!("With your permissions you can't change anything here"));
    }
    if view.loaded.insert(Page::Invited) {
        client.send(Command::LoadGroupInvited { group_id: g.id });
    }
    let Some(list) = arrived(ui, state.group_invited.get(&g.id), t!("The invited users could not be loaded"), t!("No one has been invited")) else { return };
    table_head(ui, t!("Account|group"), t!("Invited on"));
    let mut list: Vec<_> = list.iter().collect();
    list.sort_by_key(|i| i.time);
    for i in list {
        let (first, revoke) = table_row(ui, i.steam_id, 50.0, &moment(i.time, false), may.then(|| t!("Revoke|invite")));
        view.people.push(person(ui, state, i.steam_id, first.shrink2(vec2(4.0, 0.0)), false));
        if revoke {
            view.ask.modal = Some(GroupModal::ConfirmRevoke { group_id: g.id, steam_id: i.steam_id });
        }
    }
}

fn bans(ui: &mut Ui, state: &Client, client: &impl Sender, g: &ChatGroup, me: u32, view: &mut View) {
    if !g.effective_permissions(me).has(ChatRight::Ban) {
        locked(ui, t!("With your permissions you can't change anything here"));
        s::text(ui, t!("The list of banned accounts is hidden: only members who may ban people from this group chat can see it."), 14.0, 20.0, SOFT);
        return;
    }
    if view.loaded.insert(Page::Bans) {
        client.send(Command::LoadGroupBanList { group_id: g.id });
    }
    let Some(list) = arrived(ui, state.group_bans.get(&g.id), t!("The bans could not be loaded"), t!("No one has been banned")) else { return };
    table_head(ui, t!("Account|group"), t!("Banned on"));
    for ban in list {
        let (first, unban) = table_row(ui, ban.steam_id, 50.0, &moment(ban.time_banned, false), Some(t!("Unban|steam")));
        view.people.push(person(ui, state, ban.steam_id, first.shrink2(vec2(4.0, 0.0)), true));
        if unban {
            view.ask.modal = Some(GroupModal::ConfirmUnban { group_id: g.id, steam_id: ban.steam_id });
        }
    }
}

// ---------- a chat without a name ----------

fn save(ui: &mut Ui, client: &impl Sender, g: &ChatGroup, view: &mut View) {
    body(ui, t!("Once this group chat is saved, you can"), 16.0);
    for line in [
        t!("Name the group"),
        t!("Give the group an avatar and a tagline"),
        t!("Decide who is an admin and what each member may do"),
        t!("Create additional text channels"),
    ] {
        let words = wrapped(ui, line, s::font_light(16.0), 0.0, 19.0, ui.available_width() - 40.0);
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), words.size().y), Sense::hover());
        ui.painter().circle_filled(rect.min + vec2(26.0, 10.0), 2.5, SOFT);
        s::galley(ui.painter(), rect.min + vec2(40.0, 9.5), Align::Min, words, SOFT);
    }
    ui.add_space(48.0);
    s::field_title(ui, t!("Name this chat:"));
    let text = &mut view.draft;
    let field = s::input(ui, text, "", ui.available_width(), false);
    w::autofocus(&field, true);
    let wanted = field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
    let ready = !text.trim().is_empty();
    ui.add_space(24.0);
    let clicked = button_below(ui, t!("Save Group Chat"), Look::Blue, ready, ui.available_width(), 0.0);
    if ready && (wanted || clicked) {
        client.send(Command::SaveChatGroup { group_id: g.id, name: text.trim().to_owned() });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Pos2, PointerButton};
    use model::{ChatGroupMember, ChatRoleActions, Persona};
    use std::cell::RefCell;

    #[derive(Default)]
    struct Sent(RefCell<Vec<String>>);

    impl Sender for Sent {
        fn send(&self, cmd: Command) {
            self.0.borrow_mut().push(format!("{cmd:?}"));
        }
    }

    const ME: SteamId = 76561197960265738;
    const WREN: SteamId = 76561197960265748;

    /// A group with the roles Captains, Referees and that of everybody. `mine`: what I have.
    fn steam(owner: SteamId, mine: &[u64]) -> Client {
        let role = |role_id, name: &str, ordinal| ChatRole { role_id, name: name.into(), ordinal };
        let room = |id, name: &str, voice_allowed| ChatRoomChannel { id, name: name.into(), voice_allowed, sort_order: id as u32, ..Default::default() };
        let member = |steam_id, role_ids: &[u64]| ChatGroupMember { steam_id, account_id: steam_id_to_account(steam_id), state: 2, role_ids: role_ids.into(), ..Default::default() };
        let g = ChatGroup {
            id: 7,
            name: "Squad".into(),
            owner_id: owner,
            default_chat_id: 1,
            default_role_id: 9,
            rooms: vec![room(1, "Home", false), room(2, "raids", false), room(3, "trades", false), room(4, "Lobby", true)],
            roles: vec![role(1, "Captains", 0), role(2, "Referees", 1), role(9, "#ChatRoomRole_Member", 2)],
            role_actions: vec![
                ChatRoleActions { role_id: 1, ..ChatRoleActions::all() },
                ChatRoleActions { role_id: 2, can_kick: true, can_chat: true, ..Default::default() },
                ChatRoleActions { role_id: 9, can_chat: true, ..Default::default() },
            ],
            my_role_ids: mine.into(),
            members: vec![member(ME, mine), member(WREN, &[2, 9])],
            ..Default::default()
        };
        let mut state = Client { steam_id: ME, ..Default::default() };
        state.chat_groups.insert(7, g);
        state.personas.insert(WREN, Persona { steam_id: WREN, name: "Wren".into(), ..Default::default() });
        state
    }

    struct Bench {
        egui: Context,
        state: Client,
        sent: Sent,
        view: View,
        time: f64,
        shapes: Vec<egui::epaint::ClippedShape>,
        stays: bool,
    }

    impl Bench {
        fn new(state: Client, page: Page) -> Self {
            let egui = Context::default();
            egui_extras::install_image_loaders(&egui);
            ui::install_fonts(&egui);
            ui::Theme { widget_style: ui::WidgetStyle::Steam, ..ui::Theme::nevko() }.apply(&egui);
            let mut b = Self { egui, state, sent: Sent::default(), view: View { page, ..Default::default() }, time: 0.0, shapes: Vec::new(), stays: true };
            b.frame(vec![]);
            b.frame(vec![]);
            b
        }

        fn frame(&mut self, events: Vec<egui::Event>) {
            self.time += 0.1;
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, SIZE.into())), time: Some(self.time), events, ..Default::default() };
            let mut out = self.egui.run_ui(input, |ui| self.stays = draw(ui, &self.state, &self.sent, 7, &mut self.view));
            out.textures_delta.clear();
            self.shapes = out.shapes;
        }

        fn texts(&self) -> Vec<(String, Rect)> {
            window::texts(&self.shapes)
        }

        fn place(&self, text: &str) -> Rect {
            self.texts().into_iter().rev().find(|t| t.0 == text).unwrap_or_else(|| panic!("no {text:?} in {:?}", self.texts())).1
        }

        fn has(&self, text: &str) -> bool {
            self.texts().iter().any(|t| t.0 == text)
        }

        fn click_at(&mut self, pos: Pos2) -> Vec<String> {
            self.frame(vec![egui::Event::PointerMoved(pos)]);
            for pressed in [true, false] {
                self.frame(vec![egui::Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Default::default() }]);
            }
            self.frame(vec![]);
            self.sent.0.take()
        }

        fn click(&mut self, text: &str) -> Vec<String> {
            self.click_at(self.place(text).center())
        }

        /// The arrows at the end of the row with this text: up and down.
        fn arrows(&self, text: &str) -> Vec<(Rect, Color32)> {
            let y = self.place(text).center().y;
            window::rects(&self.shapes).into_iter().filter(|(r, _)| r.size() == vec2(24.0, 15.0) && (r.center().y - y).abs() < 20.0).collect()
        }

        /// The rail of the switch in the row with this text, and its color.
        fn switch(&self, text: &str) -> (Rect, Color32) {
            let y = self.place(text).center().y;
            window::rects(&self.shapes).into_iter().filter(|(r, _)| (r.height() - 32.0 / 3.0).abs() < 0.01 && r.width() > 0.0 && (r.center().y - y).abs() < 5.0).next_back().expect("a switch")
        }

        /// Clicks the switch in the row with this text.
        fn flip(&mut self, text: &str) -> Vec<String> {
            let rail = self.switch(text).0;
            self.click_at(pos2(rail.left() + 10.0, rail.center().y))
        }

        /// Types at the end of the field that has the keyboard.
        fn write(&mut self, text: &str) {
            self.key(Key::End);
            self.frame(vec![egui::Event::Text(text.into())]);
        }

        /// Scrolls to the end of the page.
        fn scroll(&mut self) {
            self.frame(vec![egui::Event::PointerMoved(pos2(600.0, 300.0))]);
            self.frame(vec![egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: vec2(0.0, -3000.0), phase: egui::TouchPhase::Move, source: egui::MouseWheelSource::Trackpad, modifiers: Default::default() }]);
            (0..20).for_each(|_| self.frame(vec![]));
        }

        fn escape(&mut self) {
            self.frame(vec![egui::Event::Key { key: Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() }]);
        }

        fn key(&mut self, key: Key) -> Vec<String> {
            self.frame(vec![egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() }]);
            self.frame(vec![]);
            self.sent.0.take()
        }
    }

    fn change(change: &str) -> Vec<String> {
        vec![format!("ChangeGroup {{ group_id: 7, change: {change} }}")]
    }

    #[test]
    fn the_window_has_steams_sizes_and_colors() {
        let mut b = Bench::new(steam(ME, &[9]), Page::Roles);
        let rects = window::rects(&b.shapes);
        let nav = rects.iter().find(|r| r.1 == hex(0x2a2d34)).unwrap().0;
        assert!((140.0..=220.0).contains(&nav.width()) && nav.height() == 600.0, "{nav:?}");
        let title = b.place("PERMISSIONS");
        assert!((title.center().y - 50.0).abs() < 4.0, "the title is 36 high and begins at 32: {title:?}");
        let role = rects.iter().find(|r| r.1 == s::MENU && r.0.height() == 32.0 && r.0.left() == nav.right() + 24.0).expect("the rows of the roles").0;
        assert_eq!(role.left(), nav.right() + 24.0);
        let rows: Vec<f32> = rects.iter().filter(|r| r.1 == s::MENU && r.0.size().y == 32.0 && r.0.left() == role.left()).map(|r| r.0.top()).collect();
        assert!(rows.len() == 3 && rows[1] - rows[0] == 40.0, "{rows:?}");
        b.click("Referees");
        let rows: Vec<_> = window::rects(&b.shapes).into_iter().filter(|r| r.0.height() == 42.0 && r.1.a() == 0x80).map(|r| r.0.top()).collect();
        assert!(rows.len() >= 3 && rows[1] - rows[0] == 54.0, "{rows:?}");
        (0..5).for_each(|_| b.frame(vec![]));
        let (on, off) = (b.switch("Send Messages"), b.switch("Link and Unlink Broadcasts"));
        assert_eq!((on.1, off.1), (hex(0x2d5a81), hex(0x26292e)));
        let row = window::rects(&b.shapes).into_iter().find(|r| r.0.height() == 42.0 && r.0.contains(on.0.center())).unwrap().0;
        assert!((row.right() - 12.0 - 40.0 + 8.0 / 3.0 - on.0.left()).abs() < 0.01 && (on.0.width() - 36.0).abs() < 0.01, "{row:?} {on:?}");
    }

    #[test]
    fn a_right_is_switched_at_once() {
        let mut b = Bench::new(steam(ME, &[9]), Page::Roles);
        b.click("Referees");
        assert_eq!(b.flip("Send Messages"), change("SetRight { role: 2, right: Chat, on: false }"));
        // Steam has not answered, but the row shows what was asked for.
        assert_eq!(b.flip("Send Messages"), change("SetRight { role: 2, right: Chat, on: true }"));
        // Without an answer it goes back to what is known.
        b.flip("Send Messages");
        b.time += WAIT;
        b.frame(vec![]);
        assert_eq!(b.flip("Send Messages"), change("SetRight { role: 2, right: Chat, on: false }"));
        assert!(b.view.switched.len() == 1, "{:?}", b.view.switched);
        b.state.chat_groups.get_mut(&7).unwrap().apply(&GroupChange::SetRight { role: 2, right: ChatRight::Chat, on: false });
        b.frame(vec![]);
        assert!(b.view.switched.is_empty());
        // Nobody gives everybody the roles to change.
        b.click("BACK TO PERMISSIONS");
        b.click("Everyone");
        assert_eq!(b.flip("Edit Roles"), Vec::<String>::new());
        assert!(!b.has("Delete Role") && !b.has("ROLE NAME"));
    }

    #[test]
    fn who_has_no_right_sees_no_control() {
        for (page, gone) in [
            (Page::General, vec!["Add Icon"]),
            (Page::Channels, vec!["Create new text channel", "Create new voice channel", "DELETE"]),
            (Page::Roles, vec!["Add New Role", "EDIT"]),
            (Page::Links, vec!["Create Invite Link", "Copy"]),
            (Page::Bans, vec!["Unban"]),
        ] {
            let b = Bench::new(steam(WREN, &[9]), page);
            for text in &gone {
                assert!(!b.has(text), "{text} on {page:?}: {:?}", b.texts());
            }
            assert!(b.arrows(if page == Page::Channels { "trades" } else { "GENERAL" }).is_empty());
            let owner = Bench::new(steam(ME, &[9]), page);
            // The list of the banned is empty.
            assert!(page == Page::Bans || owner.has(gone[0]), "{:?}", owner.texts());
        }
        // The rights of a role are there to read.
        let mut b = Bench::new(steam(WREN, &[9]), Page::Roles);
        assert_eq!(b.click("Referees"), Vec::<String>::new());
        assert!(b.has("Send Messages") && !b.has("Delete Role") && !b.has("ROLE NAME"));
        assert_eq!(b.flip("Send Messages"), Vec::<String>::new());
    }

    #[test]
    fn a_role_can_be_changed_from_above_only() {
        let mut b = Bench::new(steam(WREN, &[1, 9]), Page::Roles);
        assert!(b.has("VIEW") && b.has("EDIT"), "{:?}", b.texts());
        b.click("Captains");
        assert!(!b.has("Delete Role"), "my own highest role");
        b.click("BACK TO PERMISSIONS");
        b.click("Referees");
        b.scroll();
        assert_eq!(b.click("Delete Role"), Vec::<String>::new());
        assert!(matches!(b.view.ask.modal, Some(GroupModal::ConfirmDeleteRole { role: 2, .. })));
        assert_eq!(b.click("Delete"), change("DeleteRole { role: 2 }"));
        // The page of a role that is gone gives way to the list.
        b.state.chat_groups.get_mut(&7).unwrap().apply(&GroupChange::DeleteRole { role: 2 });
        b.frame(vec![]);
        b.frame(vec![]);
        assert!(b.view.role.is_none() && b.has("Captains"));
    }

    #[test]
    fn rows_move_past_their_neighbors() {
        let mut b = Bench::new(steam(ME, &[9]), Page::Roles);
        let dead = s::MENU.gamma_multiply(0.4);
        let arrows = b.arrows("Captains");
        assert_eq!(arrows.iter().map(|a| a.1 == dead).collect::<Vec<_>>(), [true, false], "the first role goes down only");
        assert_eq!(b.click_at(arrows[1].0.center()), change("MoveRole { role: 1, ordinal: 1 }"));
        assert_eq!(b.click_at(b.arrows("Referees")[0].0.center()), change("MoveRole { role: 2, ordinal: 0 }"));
        assert!(b.arrows("Everyone").is_empty());

        let mut b = Bench::new(steam(ME, &[9]), Page::Channels);
        assert!(b.arrows("Home").is_empty() && b.arrows("Lobby").is_empty());
        let arrows = b.arrows("raids");
        assert_eq!(arrows.iter().map(|a| a.1 == dead).collect::<Vec<_>>(), [true, false], "nothing goes before the home channel");
        assert_eq!(b.click_at(arrows[1].0.center()), change("MoveChannel { chat_id: 2, after: 3 }"));
        // Up is the neighbor's way down, as in Steam.
        assert_eq!(b.click_at(b.arrows("trades")[0].0.center()), change("MoveChannel { chat_id: 2, after: 3 }"));
    }

    #[test]
    fn a_name_is_saved_when_its_field_is_left() {
        let mut b = Bench::new(steam(ME, &[9]), Page::General);
        b.click("Squad");
        b.write("!");
        assert!(b.sent.0.borrow().is_empty());
        assert_eq!(b.key(Key::Enter), ["RenameChatGroup { group_id: 7, name: \"Squad!\" }"]);
        assert!(b.has("Squad!"), "it stays until Steam answers");
        // Escape closes a question first, then the window, and saves nothing.
        let mut b = Bench::new(steam(ME, &[9]), Page::General);
        b.view.ask.modal = Some(refusal("No.".into()));
        b.frame(vec![]);
        b.escape();
        assert!(b.stays && b.view.ask.modal.is_none());
        b.click("Squad");
        b.write("?");
        b.escape();
        assert!(!b.stays && b.sent.0.borrow().is_empty());
    }

    #[test]
    fn a_name_is_saved_when_another_page_is_opened() {
        let mut b = Bench::new(steam(ME, &[9]), Page::General);
        b.click("Squad");
        b.write("!");
        assert_eq!(b.click("CHANNELS"), ["RenameChatGroup { group_id: 7, name: \"Squad!\" }"]);
        assert_eq!(b.view.page, Page::Channels);
        assert_eq!(b.click("GENERAL"), Vec::<String>::new());
        // The same goes for the name of a role.
        let mut b = Bench::new(steam(ME, &[9]), Page::Roles);
        b.click("Referees");
        b.click("Referees");
        b.write("!");
        assert_eq!(b.click("PERMISSIONS"), change("RenameRole { role: 2, name: \"Referees!\" }"));
        assert!(b.view.role.is_none() && b.has("Captains"));
    }

    #[test]
    fn lists_are_asked_for_once_and_taken_back_after_a_question() {
        let mut b = Bench::new(steam(ME, &[9]), Page::Invited);
        assert_eq!(b.sent.0.take(), ["LoadGroupInvited { group_id: 7 }"]);
        b.state.group_invited.insert(7, Ok(vec![model::GroupInvited { steam_id: WREN, actor: ME, time: 1_800_000_000 }]));
        b.frame(vec![]);
        assert!(b.has("Wren") && b.sent.0.borrow().is_empty());
        assert_eq!(b.click("Revoke"), Vec::<String>::new());
        assert_eq!(b.click("Revoke"), change(&format!("RevokeInvite {{ steam_id: {WREN} }}")));

        let mut b = Bench::new(steam(ME, &[9]), Page::Links);
        assert_eq!(b.sent.0.take(), ["LoadGroupInviteLinks { group_id: 7 }"], "no link is made that nobody asked for");
        b.state.group_invite_links.insert(7, Ok(vec![]));
        b.frame(vec![]);
        assert_eq!(b.click("Create Invite Link"), ["CreateGroupInviteLink { group_id: 7, chat_id: Some(1), seconds_valid: 86400 }"]);
        b.state.group_invite_links.insert(7, Ok(vec![model::GroupInviteLink { code: "Ab1".into(), creator: ME, expires: 0, chat_id: 1 }]));
        assert_eq!(hear(&mut b.view, &Event::GroupLinkMade { group_id: 7, result: Ok("Ab1".into()) }), None);
        b.frame(vec![]);
        assert_eq!(b.texts().iter().filter(|t| t.0 == "https://s.team/chat/Ab1").count(), 2, "over the list and in it: {:?}", b.texts());
        assert!(b.has("NEVER"));
    }

    #[test]
    fn a_new_link_is_the_one_that_steam_made() {
        let link = |code: &str, expires| model::GroupInviteLink { code: code.into(), creator: WREN, expires, chat_id: 1 };
        let mut b = Bench::new(steam(ME, &[9]), Page::Links);
        b.sent.0.take();
        // Asked for before the list has come, which shows somebody else's link first.
        assert_eq!(b.click("Create Invite Link").len(), 1);
        b.state.group_invite_links.insert(7, Ok(vec![link("OldOfWren", 0)]));
        b.frame(vec![]);
        assert!(b.view.link.is_none() && b.has("Loading...") && !b.has("Copy"));
        b.state.group_invite_links.insert(7, Ok(vec![link("OldOfWren", 0), link("NewOfMe", 4_000_000_000)]));
        hear(&mut b.view, &Event::GroupLinkMade { group_id: 7, result: Ok("NewOfMe".into()) });
        b.frame(vec![]);
        assert!(b.has("Copy") && b.texts().iter().filter(|t| t.0 == "https://s.team/chat/NewOfMe").count() == 2, "{:?}", b.texts());

        // Steam refuses, and one can try again.
        let mut b = Bench::new(steam(ME, &[9]), Page::Links);
        b.click("Create Invite Link");
        assert_eq!(b.click("Create Invite Link"), Vec::<String>::new());
        assert!(hear(&mut b.view, &Event::GroupLinkMade { group_id: 7, result: Err("No.".into()) }).is_some());
        b.frame(vec![]);
        b.frame(vec![]);
        assert!(b.has("No.") && !b.has("Loading..."));
        b.escape();
        assert_eq!(b.click("Create Invite Link").len(), 1);
        // Without a connection nothing answers.
        b.time += LINK;
        b.frame(vec![]);
        assert_eq!(b.click("Create Invite Link").len(), 1);
    }

    #[test]
    fn a_button_keeps_the_keyboard_while_its_list_scrolls() {
        let mut state = steam(ME, &[9]);
        state.group_bans.insert(7, Ok((0..30).map(|n| model::GroupBanInfo { steam_id: WREN + n, actor: ME, time_banned: 1_700_000_000, reason: String::new() }).collect()));
        let mut b = Bench::new(state, Page::Bans);
        // Behind the six pages and the way out.
        (0..8).for_each(|_| _ = b.key(Key::Tab));
        let focus = b.egui.memory(|m| m.focused());
        b.scroll();
        assert!(focus.is_some() && b.egui.memory(|m| m.focused()) == focus);
        assert!(b.has("Unban"));
    }

    #[test]
    fn invited_people_have_a_name_only() {
        let mut state = steam(ME, &[9]);
        state.group_invited.insert(7, Ok(vec![model::GroupInvited { steam_id: WREN, actor: ME, time: 1_800_000_000 }]));
        state.group_bans.insert(7, Ok(vec![model::GroupBanInfo { steam_id: WREN, actor: ME, time_banned: 1_700_000_000, reason: String::new() }]));
        let b = Bench::new(state.clone(), Page::Invited);
        assert!(b.has("Wren") && !b.has("Offline") && !b.view.people.is_empty(), "{:?}", b.texts());
        assert!((b.place("Wren").center().y - b.place("Revoke").center().y).abs() < 2.0);
        let b = Bench::new(state, Page::Bans);
        assert!(b.has("Wren") && b.has("Offline") && !b.view.people.is_empty(), "{:?}", b.texts());
    }

    #[test]
    fn a_link_ends_on_a_date_in_numbers() {
        let day = (2026, 1, 5);
        assert_eq!(i18n::Lang::ALL.map(|l| (l.code(), in_numbers(l, day))), [("en", "1/5/2026"), ("fr", "05/01/2026"), ("es", "5/1/2026"), ("ru", "05.01.2026"), ("zh", "2026/1/5")].map(|(l, d)| (l, d.to_owned())));
        // The clock depends on where the test runs.
        let (list, link) = (moment(1_798_383_900, false), moment(1_798_383_900, true));
        assert!(list.contains(" 2026, ") && link.contains("/2026, ") && list.ends_with('M'), "{list}, {link}");
    }

    #[test]
    fn a_chat_without_a_name_can_be_kept() {
        let mut state = steam(ME, &[9]);
        state.chat_groups.get_mut(&7).unwrap().name.clear();
        let mut b = Bench::new(state, Page::Roles);
        assert!(b.view.page == Page::Save && b.has("INVITE LINKS") && !b.has("PERMISSIONS"));
        b.frame(vec![egui::Event::Text("Night Shift".into())]);
        assert_eq!(b.key(Key::Enter), ["SaveChatGroup { group_id: 7, name: \"Night Shift\" }"]);
        // Another name that comes first is not changed by what was typed here.
        b.state.chat_groups.get_mut(&7).unwrap().name = "Chosen elsewhere".into();
        b.frame(vec![]);
        b.frame(vec![]);
        assert!(b.view.page == Page::General && b.has("Chosen elsewhere") && b.sent.0.borrow().is_empty());
    }
}
