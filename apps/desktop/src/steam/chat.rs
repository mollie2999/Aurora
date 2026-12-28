//! The chats: their window with a tab for each, and the inside of a chat with a
//! friend or with a group, which the pages and the overlay of a game show too.
//! There is no picture of this window; sizes and colors come from the files of
//! the Steam client.

use super::friends::{Cx, HEADER, cut, end_shadows, finish, hand, main_name, name_line, nickname, over, spot, state_line, tone, with_cx};
use super::picker::{self, Completion, Picked, Whose};
use super::{chat_report, effects, friends as list, friends_card as card, friends_dialogs as dialogs, friends_menu as menu, game_invite, glyphs, group_settings, settings_window, voice};
use crate::app::SteamApp;
use crate::builtin::{chat_outgoing as outgoing, chat_render};
use crate::builtin::community::{Attach, Sender, attach};
use crate::builtin::group_chat::{self, ChatTarget, GroupModal, GroupUiState};
use client::{ChatRecipient, Command, State as Client};
use egui::{Align, Align2, Color32, CornerRadius, Id, Key, Margin, Modifiers, PointerButton, Rect, Role, ScrollArea, Sense, Ui, UiBuilder, Vec2, ViewportId, WidgetInfo, pos2, vec2};
use extensions::Action;
use i18n::t;
use model::chat::Part as Piece;
use model::{ChatGroup, ChatMessage, ChatRoomId, GroupChatId, GroupMessage, Persona, PersonaState, Relationship, SteamId, art, steam_id_to_account};
use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use ui::Theme;
use ui::steam_style::{self as s, hex};
use ui::widgets::{self as w, EditMenu};

/// Size of the window at first, and the smallest one.
pub const FIRST_SIZE: [f32; 2] = [740.0, 650.0];
const LEAST_SIZE: [f32; 2] = [400.0, 400.0];

pub(super) const SQUARE: CornerRadius = CornerRadius::ZERO;
/// The tab in front and the line under the tabs.
const FRONT: Color32 = hex(0x3a3e46);
const TAB: Vec2 = vec2(189.0, 36.0);
/// Height of the row with the tabs.
const TABS_HIGH: f32 = 45.0;
/// The channels at the left of a group and its members at the right.
pub(super) const CHANNELS_WIDE: f32 = 200.0;
const MEMBERS_WIDE: f32 = 220.0;
/// Text of a message, and of one's own in a group.
const TEXT: Color32 = hex(0xc1c6cf);
const OWN_TEXT: Color32 = hex(0x969aa1);
/// Links in messages.
const LINK: Color32 = hex(0x6dcff6);
/// The block with the field, and what is sunk in it.
const BLOCK: Color32 = hex(0x22252b);
const SUNK: Color32 = hex(0x1b1c20);
/// The most that Steam takes in one message.
const LONGEST: usize = 5000;
/// The cards of invitations are drawn with the spacing of the other pages.
const CARD_SPACING: Vec2 = vec2(8.0, 6.0);
/// What somebody does, told with "/me".
const DEED: Color32 = hex(0x2984af);

/// What this view remembers between frames.
#[derive(Default)]
pub struct State {
    /// The open chats from left to right. The one in front is
    /// `FriendsWindow::chat`.
    tabs: Vec<ChatTarget>,
    /// What is written in the fields of the friends' chats.
    drafts: HashMap<SteamId, String>,
    /// The field, the channel and the members of each group.
    groups: HashMap<GroupChatId, GroupUiState>,
    /// The window was asked for: it comes to the front, also when it is open.
    asked: bool,
    /// It is on screen.
    seen: bool,
    /// The title it was given last.
    title: String,
    /// The chat whose tab was last brought into sight, and in how much room.
    in_sight: Option<(ChatTarget, i32)>,
    /// The chat in front is read, see [`State::reads`].
    read: bool,
    /// Who may write although they are no friends. Steam keeps it for a day.
    /// shortcut: ours ends with Aurora; when that disturbs, save it with its time.
    allowed: HashSet<SteamId>,
    /// The dialog for a group chat that begins in the chat with a friend.
    start: GroupUiState,
    /// Comes up over the chat in front, whichever that is by then.
    notice: Option<GroupModal>,
    card: card::State,
}

impl State {
    /// Whether new messages of the chat in front are seen when they come: the
    /// window has the keyboard and the chat is scrolled to its end. Steam also
    /// looks at how long the player has done nothing; Aurora does not know it.
    pub fn reads(&self, ctx: &egui::Context) -> bool {
        // A window that is covered draws no frame in which it could notice this.
        self.read && ctx.input(|i| i.raw.viewports.get(&window_id()).is_none_or(|v| v.focused != Some(false)))
    }

    /// The window shows `title` from now on. If it was asked for while it was
    /// open, this is the title by which the desktop still knows it.
    fn raise(&mut self, title: &str) -> Option<String> {
        let known = std::mem::replace(&mut self.title, title.to_owned());
        (std::mem::take(&mut self.asked) && self.seen).then_some(known)
    }

    /// Whether something in a chat waits to be read. In the one in front, what
    /// has just come is not marked as read yet, but it is on screen.
    fn unread(&self, state: &Client, target: ChatTarget, front: bool) -> bool {
        let seen = front && self.read;
        match target {
            // Somebody who calls waits too.
            ChatTarget::Friend(id) if voice::calls(state, id) => true,
            ChatTarget::Friend(id) => !seen && state.unread.get(&id).is_some_and(|n| *n > 0),
            ChatTarget::Group(id) => state.chat_groups.get(&id).is_some_and(|g| {
                let channel = self.groups.get(&id).and_then(|s| s.chat_id).filter(|_| seen);
                g.unread_count() > channel.and_then(|c| g.channel(c)).map_or(0, |c| c.unread_badge())
            }),
        }
    }

    /// Notes whether the chat in front is read in this frame.
    fn read_now(&mut self, read: bool) -> bool {
        self.read = read;
        read
    }

    /// Whether to warn of somebody who is no friend. Who writes to them has
    /// made up their mind.
    fn warns(&self, state: &Client, id: SteamId) -> bool {
        let known = matches!(state.friends.get(&id), Some(Relationship::Friend | Relationship::Blocked | Relationship::Ignored));
        state.friends_loaded && !known && id != state.steam_id && !self.allowed.contains(&id)
    }

    /// Closes the chats of an account that is no longer signed in, with all that
    /// was written in their fields.
    pub fn forget_account(&mut self) {
        *self = Self { seen: self.seen, ..Default::default() };
    }

    /// Asks again for what was said, after a time without a connection. The chats
    /// with groups ask by themselves when they are shown.
    pub fn load_again(&mut self, client: &impl Sender) {
        for target in &self.tabs {
            if let ChatTarget::Friend(friend) = *target {
                client.send(Command::LoadHistory { friend });
            }
        }
        for group in self.groups.values_mut() {
            group.loaded_groups.clear();
            group.loaded_channels.clear();
        }
    }
}

pub fn window_id() -> ViewportId {
    ViewportId::from_hash_of("chat-window")
}

/// Opens a chat in the window with the chats. False where this look is not used
/// or the chats have another place.
pub fn open(app: &mut SteamApp, ctx: &egui::Context, target: ChatTarget) -> bool {
    if !ui::steam(&app.prefs.theme) || app.bigpicture.active {
        return false;
    }
    if !crate::parental::may(app, Some(model::parental::Feature::Friends), None) {
        return true;
    }
    let state = &mut app.steam.chat;
    if !state.tabs.contains(&target) {
        state.tabs.push(target);
    }
    if let ChatTarget::Friend(friend) = target {
        app.client.send(Command::LoadHistory { friend });
    }
    state.asked = true;
    ctx.data_mut(|d| d.remove::<bool>(untouched()));
    app.friends_window.chat = Some(target);
    ctx.request_repaint_of(ViewportId::ROOT);
    ctx.request_repaint_of(window_id());
    true
}

/// A friend calls: as in Steam their chat opens, behind the one that is in front.
/// Not over a game, where a pop-up or the overlay tells of it. A window that opens
/// for it leaves the keyboard alone: what somebody types in another program must
/// not get into the chat.
pub fn ring(app: &mut SteamApp, ctx: &egui::Context, friend: SteamId) {
    if app.state.closed(model::parental::Feature::Friends) || !ui::steam(&app.prefs.theme) || app.bigpicture.active || app.overlay.ingame.is_some() || app.state.playing.is_some() {
        return;
    }
    if app.friends_window.chat.is_none() {
        ctx.data_mut(|d| d.insert_temp(untouched(), true));
    }
    let target = ChatTarget::Friend(friend);
    if !app.steam.chat.tabs.contains(&target) {
        app.steam.chat.tabs.push(target);
        app.client.send(Command::LoadHistory { friend });
    }
    app.friends_window.chat.get_or_insert(target);
    ctx.request_repaint_of(ViewportId::ROOT);
    ctx.request_repaint_of(window_id());
}

/// Shows a notice over the chat in front, or over the list when that has the
/// keyboard or no chat is open. False where neither window is there.
pub fn tell(app: &mut SteamApp, ctx: &egui::Context, title: &str, text: &str) -> bool {
    if !ui::steam(&app.prefs.theme) || app.bigpicture.active {
        return false;
    }
    let modal = Some(GroupModal::Notice { title: title.into(), text: text.into() });
    // The tab of a group that is gone is still there in this frame.
    let there = |t: &ChatTarget| if let ChatTarget::Group(id) = t { app.state.chat_groups.contains_key(id) } else { true };
    let chat = app.steam.chat.tabs.iter().any(there);
    let in_list = ctx.input(|i| i.raw.viewports.get(&list::window_id()).is_some_and(|v| v.focused == Some(true)));
    let window = if chat && !(app.friends_window.open && in_list) {
        app.steam.chat.notice = modal;
        window_id()
    } else if app.friends_window.open {
        app.friends_window.group_ui.modal = modal;
        list::window_id()
    } else {
        return false;
    };
    ctx.request_repaint_of(ViewportId::ROOT);
    ctx.request_repaint_of(window);
    true
}

/// Chooses the channel that a chat with a group shows.
pub fn choose_channel(app: &mut SteamApp, group: GroupChatId, channel: Option<ChatRoomId>) {
    if let Some(channel) = channel {
        app.steam.chat.groups.entry(group).or_default().chat_id = Some(channel);
    }
}

/// Keeps the tabs and the chat in front in step with what the rest of the app
/// and Steam did: `exists` says whether a group is still there. `window`: the
/// list is open, so what was chosen for it counts.
fn follow(tabs: &mut Vec<ChatTarget>, front: &mut Option<ChatTarget>, window: bool, exists: impl Fn(GroupChatId) -> bool) {
    let there = |target: &ChatTarget| if let ChatTarget::Group(id) = target { exists(*id) } else { true };
    if let Some(target) = *front && window && there(&target) && !tabs.contains(&target) {
        tabs.push(target);
    }
    let at = front.and_then(|f| tabs.iter().position(|t| *t == f)).unwrap_or(0);
    tabs.retain(there);
    if !front.is_some_and(|f| tabs.contains(&f)) {
        // The one after the closed tab, or the last one.
        *front = tabs.get(at.min(tabs.len().saturating_sub(1))).copied();
    }
}

/// Closes a tab. Its neighbor at the right comes to the front, or else the last one.
fn close(tabs: &mut Vec<ChatTarget>, front: &mut Option<ChatTarget>, target: ChatTarget) {
    let Some(at) = tabs.iter().position(|t| *t == target) else { return };
    tabs.remove(at);
    if *front == Some(target) {
        *front = tabs.get(at.min(tabs.len().saturating_sub(1))).copied();
    }
}

pub fn show(app: &mut SteamApp, ctx: &egui::Context, actions: &mut Vec<Action>) {
    let state = &mut app.steam.chat;
    let groups = &app.state.chat_groups;
    follow(&mut state.tabs, &mut app.friends_window.chat, app.friends_window.open, |id| groups.contains_key(&id));
    let Some(front) = app.friends_window.chat else {
        state.read = false;
        if std::mem::take(&mut state.seen) {
            settings_window::closed(ctx, window_id());
            ctx.data_mut(|d| d.remove::<bool>(untouched()));
        }
        return;
    };
    let title = target_name(&app.state, front);
    if let Some(known) = state.raise(&title) && settings_window::raise(ctx, app.tray.wayland(), window_id(), &known) {
        return;
    }
    state.seen = true;
    let mut builder = settings_window::builder(ctx, window_id(), &title, app.prefs.steam_friends.chat, LEAST_SIZE);
    if is_untouched(ctx) {
        // shortcut: only Windows and macOS take that into account. On Linux the
        // desktop may give the window the keyboard, and what is typed is lost.
        builder = builder.with_active(false);
    }
    crate::friends_window::window(app, ctx, window_id(), builder, actions, draw);
}

fn target_name(state: &Client, target: ChatTarget) -> String {
    match target {
        ChatTarget::Friend(id) => state.persona(id).display_name(),
        ChatTarget::Group(id) => state.chat_groups.get(&id).map(|g| state.group_display_name(g)).unwrap_or_default(),
    }
}

fn draw(app: &mut SteamApp, ui: &mut Ui, actions: &mut Vec<Action>) {
    let ctx = ui.ctx().clone();
    let theme = app.prefs.theme.clone();
    let Some(front) = app.friends_window.chat else { return };
    let mut view = std::mem::take(&mut app.steam.chat);
    let mut asked = Vec::new();
    let mut picked = Some(front);
    let before = view.tabs.clone();
    let focused = ui.input(|i| i.viewport().focused != Some(false));
    if ui.input(|i| i.pointer.any_pressed()) {
        ctx.data_mut(|d| d.remove::<bool>(untouched()));
    }
    if ctx.memory(|m| m.top_modal_layer().is_none()) && !is_untouched(&ctx) {
        keys(ui, &mut view.tabs, &mut picked);
    }
    let open = settings_window::framed(ui, window_id(), LEAST_SIZE, 0.58, |ui| {
        let all = ui.max_rect();
        app.prefs.steam_friends.chat = all.size().into();
        let top = all.with_max_y(all.top() + TABS_HIGH);
        crate::chrome::drag_area(ui, top, true);
        with_cx(app, actions, &mut asked, |cx| tabs(ui, &mut view, cx, &mut picked, top));
        let rest = all.with_min_y(top.bottom());
        let mut inner = ui.new_child(UiBuilder::new().id_salt(("steam-chat", front_key(front))).max_rect(rest));
        inner.set_clip_rect(rest);
        inner.spacing_mut().item_spacing = Vec2::ZERO;
        let left = |ui: &Ui| (rest.bottom() - ui.cursor().top()).max(0.0);
        let seen = match front {
            ChatTarget::Friend(id) => {
                ui.painter().rect_filled(rest.with_max_y(rest.top() + 4.0), SQUARE, FRONT);
                inner.add_space(4.0);
                let warn = view.warns(&app.state, id);
                match warn.then(|| stranger(&mut inner)).flatten() {
                    Some(true) => _ = view.allowed.insert(id),
                    Some(false) => {
                        app.client.send(Command::BlockFriend { steam_id: id, block: true });
                        close(&mut view.tabs, &mut picked, front);
                    }
                    None => {}
                }
                let draft = view.drafts.entry(id).or_default();
                let high = left(&inner);
                let mut more = false;
                let seen = with_friend(&mut inner, &theme, &app.state, &app.client, id, draft, high, false, (!warn).then_some(&mut more));
                if warn {
                    // Nothing in the messages can be clicked before the choice.
                    inner.interact(seen.messages, inner.scope_id().with("stranger"), Sense::click());
                    if seen.sent {
                        view.allowed.insert(id);
                    }
                } else if more {
                    view.start.modal = Some(GroupModal::with_friend(id));
                }
                if view.read_now(focused && seen.end) && app.state.unread.contains_key(&id) {
                    actions.push(Action::MarkRead(id));
                }
                seen
            }
            ChatTarget::Group(id) => {
                let ui_state = view.groups.entry(id).or_default();
                let g = app.state.chat_groups.get(&id);
                if let Some(g) = g {
                    group_header(&mut inner, &app.state, g, ui_state);
                }
                let high = left(&inner);
                let seen = with_group(&mut inner, &theme, &app.state, &app.client, id, ui_state, actions, false, high);
                let channel = ui_state.chat_id;
                if view.read_now(focused && seen.end) && let (Some(g), Some(channel)) = (g, channel) {
                    group_chat::mark_channel(g, channel, actions);
                }
                seen
            }
        };
        actions.extend(seen.join);
        // The name over a message has the card and the menu of its author.
        with_cx(app, actions, &mut asked, |cx| {
            let g = if let ChatTarget::Group(id) = front { cx.state.chat_groups.get(&id) } else { None };
            let mut asks = None;
            for (p, resp) in seen.people.iter().chain(&seen.voices) {
                view.card.hover(ui, p.steam_id, resp.rect, resp.hovered(), false);
                menu::person_in_chat(resp, cx, p, front == ChatTarget::Friend(p.steam_id), g.map(|g| (g, &mut asks)), |_, _| {});
            }
            for (p, resp) in &seen.members {
                menu::person_in_chat(resp, cx, p, false, g.map(|g| (g, &mut asks)), |_, _| {});
            }
            if let (Some(g), Some(question)) = (g, asks) {
                view.groups.entry(g.id).or_default().modal = Some(question);
            }
            card::show(ui, &mut view.card, cx);
        });
    });
    let questions = if let ChatTarget::Group(id) = front { view.groups.entry(id).or_default() } else { &mut view.start };
    if view.notice.is_some() {
        questions.modal = view.notice.take();
    }
    group_settings::take(&mut app.steam.group_settings, &ctx, questions);
    group_chat::modals(&ctx, &theme, &app.state, &app.client, questions);
    chat_report::show(&ctx, &theme, &app.state, &app.client, None);
    if !open {
        chat_report::forget(&ctx, app.state.steam_id);
        // Steam forgets the tabs of a window that is closed.
        view.tabs.clear();
        picked = None;
    }
    let closed: Vec<ChatTarget> = before.into_iter().filter(|t| !view.tabs.contains(t)).collect();
    // The question stands where the player still is.
    let window = if !view.tabs.is_empty() { window_id() } else if app.friends_window.open { list::window_id() } else { ViewportId::ROOT };
    voice::closed(app, &closed, window);
    if picked != Some(front) {
        // The title follows the tab, and it is the main window that sets it.
        view.read = false;
        view.start.modal = None;
        ctx.request_repaint();
        ctx.request_repaint_of(ViewportId::ROOT);
    }
    app.friends_window.chat = picked;
    app.steam.chat = view;
    finish(app, &ctx, asked, actions);
    dialogs::show(app, &ctx);
    voice::questions(app, &ctx);
    chat_render::show_lightbox(&ctx, &theme);
}

/// Steam's keys for the tabs: with Ctrl, Tab and Page Down go to the next one,
/// Shift+Tab and Page Up to the one before, and W closes the one in front.
fn keys(ui: &Ui, tabs: &mut Vec<ChatTarget>, front: &mut Option<ChatTarget>) {
    let Some(at) = front.and_then(|f| tabs.iter().position(|t| *t == f)) else { return };
    let pressed = |modifiers: Modifiers, key: Key| ui.input_mut(|i| i.consume_key(modifiers, key));
    // The one with Shift comes first, since the other takes it too.
    if pressed(Modifiers::CTRL | Modifiers::SHIFT, Key::Tab) || pressed(Modifiers::CTRL, Key::PageUp) {
        *front = Some(tabs[(at + tabs.len() - 1) % tabs.len()]);
    } else if pressed(Modifiers::CTRL, Key::Tab) || pressed(Modifiers::CTRL, Key::PageDown) {
        *front = Some(tabs[(at + 1) % tabs.len()]);
    } else if pressed(Modifiers::CTRL, Key::W) {
        let target = tabs[at];
        close(tabs, front, target);
    } else {
        return;
    }
    ui.data_mut(|d| d.insert_temp(wants_field(), true));
}

/// The button over the messages that makes a group chat of the chat with a friend.
fn add_another(ui: &Ui, at: Rect) -> bool {
    let button = spot(ui, "add-another", at, t!("Make a group chat with one more friend"));
    ui.painter().circle_filled(at.center(), 16.0, hex(0x1f2126));
    glyphs::paint(ui, Rect::from_center_size(at.center(), Vec2::splat(20.0)), glyphs::ADD_PERSON, w::mix(hex(0x5c6575), Color32::WHITE, over(ui, &button)));
    s::focus(ui, &button, at, 16);
    s::tip_under(hand(button), t!("Make a group chat with one more friend")).clicked()
}

/// The warning over the messages of somebody who is no friend. True for
/// "Allow", false for "Block".
fn stranger(ui: &mut Ui) -> Option<bool> {
    let all = ui.available_rect_before_wrap();
    let labels = [t!("Block Communications"), t!("Allow Communications")];
    let wide = labels.map(|l| ui.painter().layout_no_wrap(l.to_owned(), w::font(13.0), TEXT).size().x + 24.0).into_iter().fold(0.0, f32::max).ceil();
    let side_by_side = all.width() - 80.0 - wide - 27.0;
    // Steam squeezes the text beside the buttons. In a narrow window that would
    // cover the chat, so there the buttons go under it and the picture away.
    let narrow = side_by_side < 220.0;
    let (left, room) = if narrow { (all.left() + 12.0, all.width() - 27.0) } else { (all.left() + 80.0, side_by_side) };
    let words = |text: &str, size: f32, color: u32| {
        let format = egui::TextFormat { line_height: Some((size * 1.35).round()), ..egui::TextFormat::simple(w::font(size), hex(color)) };
        let mut job = egui::text::LayoutJob::single_section(text.to_owned(), format);
        job.wrap.max_width = room;
        ui.painter().layout_job(job)
    };
    let title = words(t!("Someone outside your friends list wrote to you"), 14.0, 0xf34c2b);
    let notice = words(t!("NOTE: Nobody from Valve or Steam will EVER write to you in chat. Be wary of links, above all if they ask you to sign in to Steam. A message that is strange, unexpected, urgent or too generous is probably a scam."), 12.0, 0xbb887e);
    let more = words(&t!("More Information").to_uppercase(), 10.0, 0xe0b3aa);
    let under = if narrow { 82.0 } else { 0.0 };
    // The field and two messages stay in sight; the text scrolls if need be.
    let high = (title.size().y + notice.size().y + more.size().y + 12.0).max(70.0).min(all.height() - under - 24.0 - 150.0).max(40.0);
    let (rect, _) = ui.allocate_exact_size(vec2(all.width(), high + 24.0 + under), Sense::hover());
    ui.painter().rect_filled(rect, SQUARE, hex(0x261c1a));
    if !narrow {
        glyphs::paint(ui, Rect::from_center_size(pos2(rect.left() + 40.0, rect.center().y), Vec2::splat(48.0)), glyphs::ALERT, hex(0xf34c2b));
    }
    let text = Rect::from_min_size(pos2(left, rect.top() + 12.0), vec2(room + 12.0, high));
    let mut place = ui.new_child(UiBuilder::new().id_salt("stranger-text").max_rect(text));
    place.set_clip_rect(text.intersect(ui.clip_rect()));
    place.spacing_mut().item_spacing.y = 6.0;
    ScrollArea::vertical().id_salt("stranger-text").auto_shrink(false).show(&mut place, |ui| {
        for galley in [title, notice] {
            let (at, _) = ui.allocate_exact_size(vec2(room, galley.size().y), Sense::hover());
            ui.painter().galley(at.min, galley, TEXT);
        }
        let (at, link) = ui.allocate_exact_size(more.size(), Sense::click());
        link.widget_info(|| WidgetInfo::labeled(Role::Link, true, t!("More Information")));
        ui.painter().rect_filled(at.with_min_y(at.bottom() - 1.0), SQUARE, hex(0xbb887e).gamma_multiply(0.5));
        ui.painter().galley(at.min, more, TEXT);
        s::focus(ui, &link, at, 2);
        if hand(link).clicked() {
            crate::links::open_http("https://help.steampowered.com/faqs/view/6639-EB3C-EC79-FF60");
        }
    });
    let middle = if narrow { pos2(rect.center().x, rect.bottom() - 47.0) } else { pos2(rect.right() - 15.0 - wide / 2.0, rect.center().y) };
    let mut place = ui.new_child(UiBuilder::new().id_salt("stranger-buttons").max_rect(Rect::from_center_size(middle, vec2(wide, 70.0))));
    place.spacing_mut().item_spacing.y = 6.0;
    let block = s::button_sized(&mut place, labels[0], s::Look::Grey, 32.0, 13.0, wide).clicked();
    let allow = s::button_sized(&mut place, labels[1], s::Look::Grey, 32.0, 13.0, wide).clicked();
    if block { Some(false) } else { allow.then_some(true) }
}

fn front_key(target: ChatTarget) -> (bool, u64) {
    match target {
        ChatTarget::Friend(id) => (false, id),
        ChatTarget::Group(id) => (true, id),
    }
}

// ---------- tabs ----------

fn tabs(ui: &mut Ui, view: &mut State, cx: &mut Cx, front: &mut Option<ChatTarget>, bar: Rect) {
    ui.painter().rect_filled(bar, SQUARE, HEADER);
    let light = hex(0x47474d).gamma_multiply(0.5);
    ui.painter().rect_filled(bar.with_max_x(bar.left() + 1.0), SQUARE, light);
    let room = Rect::from_min_max(pos2(bar.left(), bar.bottom() - TAB.y), pos2(bar.right() - 101.0, bar.bottom()));
    let needed = TAB.x * view.tabs.len() as f32;
    let over_full = needed > room.width();
    let shown = if over_full { room.with_max_x(room.right() - 42.0) } else { room };
    // The tab of a chat that has come to the front must be in sight, whatever brought it there.
    let to_see = front.map(|f| (f, shown.width() as i32));
    let scroll = to_see != view.in_sight;
    view.in_sight = to_see;
    let mut asked = None;
    let mut place = ui.new_child(UiBuilder::new().id_salt("chat-tabs").max_rect(shown));
    place.set_clip_rect(shown.intersect(ui.clip_rect()));
    place.style_mut().always_scroll_the_only_direction = true;
    place.spacing_mut().scroll.floating_width = 0.0;
    place.spacing_mut().scroll.floating_allocated_width = 0.0;
    ScrollArea::horizontal().id_salt("tabs").auto_shrink(false).show(&mut place, |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing = Vec2::ZERO;
            let mut moved = None;
            for (n, &target) in view.tabs.iter().enumerate() {
                let next_is_front = *front == Some(target) || n > 0 && *front == Some(view.tabs[n - 1]);
                let is_front = *front == Some(target);
                let new = view.unread(cx.state, target, is_front);
                let (resp, wish) = tab(ui, cx, target, is_front, new, n > 0 && !next_is_front, n + 1 == view.tabs.len() && !is_front);
                if let ChatTarget::Friend(id) = target {
                    view.card.hover(ui, id, resp.rect, resp.hovered() && !resp.dragged(), true);
                }
                if scroll && is_front {
                    resp.scroll_to_me(None);
                }
                if let Some(wish) = wish {
                    asked = Some((target, wish));
                } else if resp.clicked() {
                    *front = Some(target);
                    // The keyboard goes to the field of the chat.
                    ui.data_mut(|d| d.insert_temp(wants_field(), true));
                }
                if resp.drag_started() {
                    *front = Some(target);
                }
                // A tab that is pulled over the middle of its neighbor takes its place.
                if let Some(at) = resp.interact_pointer_pos().filter(|_| resp.dragged()) {
                    let steps = ((at.x - resp.rect.center().x) / TAB.x).round() as isize;
                    let to = (n as isize + steps).clamp(0, view.tabs.len() as isize - 1) as usize;
                    if to != n {
                        moved = Some((n, to));
                    }
                }
            }
            if let Some((from, to)) = moved {
                let target = view.tabs.remove(from);
                view.tabs.insert(to, target);
            }
        });
    });
    if over_full {
        selector(ui, view, cx, front, Rect::from_min_size(pos2(shown.right(), room.top()), vec2(42.0, TAB.y)));
    }
    match asked {
        Some((target, Wish::Close)) => close(&mut view.tabs, front, target),
        // The question stands over the chat it is about.
        Some((target @ ChatTarget::Group(id), Wish::Leave)) => {
            view.groups.entry(id).or_default().modal = Some(GroupModal::ConfirmLeave { group_id: id, name: target_name(cx.state, target) });
            *front = Some(target);
        }
        _ => {}
    }
}

/// What was chosen on a tab.
#[derive(Clone, Copy)]
enum Wish {
    Close,
    Leave,
}

fn wants_field() -> Id {
    Id::unique("steam-chat-wants-field")
}

/// The window came by itself, and nobody has clicked in it yet.
fn untouched() -> Id {
    Id::unique("steam-chat-untouched")
}

fn is_untouched(ctx: &egui::Context) -> bool {
    ctx.data(|d| d.get_temp(untouched()) == Some(true))
}

/// The button with all the tabs, where they do not fit side by side.
fn selector(ui: &mut Ui, view: &State, cx: &Cx, front: &mut Option<ChatTarget>, rect: Rect) {
    let button = spot(ui, "all-tabs", rect, t!("Options"));
    let k = over(ui, &button);
    w::gradient(ui.painter(), rect, w::mix(hex(0x393e45), hex(0x60666e), k), w::mix(hex(0x2e3135), hex(0x393e45), k), false);
    s::arrow_down(ui.painter(), rect.center(), Color32::WHITE);
    s::focus(ui, &button, rect.shrink(2.0), SQUARE);
    menu::under(&hand(button), egui::RectAlign::BOTTOM_END, |rows| {
        for &target in &view.tabs {
            if rows.item(&target_name(cx.state, target)) {
                *front = Some(target);
            }
        }
    });
}

/// One tab: picture, name and cross. `new`: messages wait in it.
#[allow(clippy::too_many_arguments)]
fn tab(ui: &mut Ui, cx: &mut Cx, target: ChatTarget, front: bool, new: bool, line: bool, last_line: bool) -> (egui::Response, Option<Wish>) {
    let (rect, _) = ui.allocate_exact_size(TAB, Sense::hover());
    let resp = ui.interact(rect, ui.scope_id().with(("tab", front_key(target))), Sense::click_and_drag());
    let name = target_name(cx.state, target);
    resp.widget_info(|| WidgetInfo::selected(Role::Tab, true, front, &name));
    let top = CornerRadius { nw: 3, ne: 3, sw: 0, se: 0 };
    let hovered = ui.rect_contains_pointer(rect);
    let y = rect.center().y;
    let call = cx.state.voice.call.as_ref().filter(|c| voice::chat_of(c) == target);
    if front {
        ui.painter().rect_filled(rect, top, FRONT);
    } else if call.is_some() {
        ui.painter().rect_filled(rect, top, hex(0x293b28));
    } else if hovered {
        ui.painter().rect_filled(rect, top, Color32::from_rgba_unmultiplied(0x43, 0x49, 0x53, 0x4d));
    }
    for (x, on) in [(rect.left(), line), (rect.right() - 1.0, last_line)] {
        if on {
            ui.painter().rect_filled(Rect::from_min_size(pos2(x, rect.top() + 8.0), vec2(1.0, 20.0)), SQUARE, hex(0x5a626f));
        }
    }
    if let Some(call) = call {
        voice::on_tab(ui, rect, call, front);
    }
    let face = Rect::from_min_size(pos2(rect.left() + if call.is_some() { 26.0 } else { 10.0 }, y - 12.0), Vec2::splat(24.0));
    let cross = Rect::from_center_size(pos2(rect.right() - 18.0, y), Vec2::splat(12.0));
    let (left, person) = match target {
        ChatTarget::Friend(id) => {
            let p = cx.state.persona(id);
            if !w::paint_cover(ui, face, &art::avatar(p.avatar_hash.as_deref()), SQUARE) {
                ui.painter().rect_filled(face, SQUARE, s::MENU);
            }
            if let Some(color) = tone(&p).bar {
                state_line(ui.painter(), Rect::from_min_size(face.right_top(), vec2(2.0, 24.0)), color, list::away(&p));
            }
            (face.right() + 10.0, Some(p))
        }
        ChatTarget::Group(id) => {
            if let Some(g) = cx.state.chat_groups.get(&id) {
                list::chat_picture(ui, cx.state, g, face);
            }
            (face.right() + 6.0, None)
        }
    };
    let room = cross.left() - 8.0 - left;
    let (words, game) = match &person {
        // As in the list, with the game under the name.
        Some(p) => (name_line(ui, p, w::font(14.0), tone(p).name, room), p.in_game().then(|| (cut(ui, &list::game_name(cx.state, p), w::font(12.0), room), tone(p).line))),
        None => (cut(ui, &name, w::font(14.0), room), None),
    };
    s::galley(ui.painter(), pos2(left, if game.is_some() { y - 7.0 } else { y }), Align::Min, words, list::GROUP);
    if let Some((game, color)) = game {
        s::galley(ui.painter(), pos2(left, y + 8.0), Align::Min, game, color);
    }
    if new {
        let corner = rect.right_bottom();
        ui.painter().add(s::shaded(Rect::from_min_max(corner - vec2(100.0, 36.0), corner), 16, 8, 0.0, |p| {
            let d = ((p - corner + vec2(2.0, 4.0)) / vec2(70.0, 36.0)).length();
            hex(0xff9900).gamma_multiply(0.75 * (1.0 - d).max(0.0).powi(2))
        }));
        ui.painter().circle_filled(corner - vec2(6.0, 6.0), 2.0, hex(0xffff00));
    }
    s::focus(ui, &resp, rect.shrink(3.0), 2);
    let cut_off = spot(ui, &format!("close-{:?}", front_key(target)), cross.expand(5.0), t!("Close this tab"));
    glyphs::paint(ui, cross, glyphs::CLOSE, if cut_off.hovered() { Color32::WHITE } else { hex(0x71767f) });
    s::focus(ui, &cut_off, cross.expand(3.0), 2);
    let closed = s::tip_under(hand(cut_off), t!("Close this tab")).clicked() || resp.clicked_by(PointerButton::Middle);
    let mut wish = closed.then_some(Wish::Close);
    match (person, target) {
        (Some(p), _) => menu::person_in_chat(&resp, cx, &p, true, None, |rows, _| {
            if rows.item(t!("Close Tab")) {
                wish = Some(Wish::Close);
            }
        }),
        (None, ChatTarget::Group(id)) => menu::plain(&resp, |rows| {
            if rows.item(t!("Close Tab")) {
                wish = Some(Wish::Close);
            }
            if cx.state.chat_groups.contains_key(&id) && rows.item(t!("Leave Group Chat")) {
                wish = Some(Wish::Leave);
            }
        }),
        _ => {}
    }
    (resp, wish)
}

// ---------- messages ----------

/// What stands in the history of a chat, one under the other.
#[derive(Debug, PartialEq, Clone, Copy)]
enum Part {
    /// The line with a day, by the seconds of its midnight on the local clock.
    Day(i64),
    /// Who wrote the messages that follow, taken from this one.
    Author(usize),
    Message(usize),
    /// What the server tells, at the right.
    Notice(usize),
}

/// What the order of the history needs to know of a message.
struct Mark {
    from: SteamId,
    time: u64,
    notice: bool,
    /// An invitation stands by itself.
    alone: bool,
    /// Told with "/me". It has the name of its author in its own row.
    deed: bool,
}

const DAY: i64 = 86_400;

/// Steam's rules: a new author, five minutes without a word, another day or
/// words after nothing but "/me" begin a new block; a day that begins gets a
/// line, and so does today when nobody has written yet. `clock` turns a time
/// into seconds of the local clock.
fn arrange(marks: impl Iterator<Item = Mark>, now: u64, clock: impl Fn(u64) -> i64) -> Vec<Part> {
    let midnight = |time: u64| clock(time).div_euclid(DAY) * DAY;
    let today = midnight(now);
    let mut out = Vec::new();
    let mut last: Option<Mark> = None;
    // The block has nothing but "/me" so far.
    let mut deeds = false;
    for (n, mark) in marks.enumerate() {
        let day = midnight(mark.time);
        let new_day = match &last {
            // A history that begins today says so by its times.
            None => day != today,
            Some(before) => midnight(before.time) != day,
        };
        if new_day {
            out.push(Part::Day(day));
        }
        if mark.notice {
            out.push(Part::Notice(n));
        } else {
            let same = last.as_ref().is_some_and(|b| b.from == mark.from && !b.notice && !b.alone && !mark.alone && mark.time.saturating_sub(b.time) <= 300) && (mark.deed || !deeds);
            let begins = new_day || !same;
            if begins && !mark.deed {
                out.push(Part::Author(n));
            }
            deeds = mark.deed && (begins || deeds);
            out.push(Part::Message(n));
        }
        last = Some(mark);
    }
    if last.is_some_and(|b| midnight(b.time) != today) {
        out.push(Part::Day(today));
    }
    out
}

/// A time in seconds of the local clock.
/// shortcut: other systems than Linux get UTC, as `ui::date` gives everywhere;
/// when that one learns the local time, use it here too.
pub(super) fn local(unix: u64) -> i64 {
    #[cfg(target_os = "linux")]
    {
        let at = unix as libc::time_t;
        // SAFETY: `tm` is plain data that the call fills in; both pointers are valid.
        let mut tm = unsafe { std::mem::zeroed::<libc::tm>() };
        if !unsafe { libc::localtime_r(&at, &mut tm) }.is_null() {
            return unix as i64 + tm.tm_gmtoff as i64;
        }
    }
    unix as i64
}

pub(super) fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// 1 January 1970 was a Thursday.
pub(crate) fn weekday(clock: i64) -> &'static str {
    let names = [t!("Thursday"), t!("Friday"), t!("Saturday"), t!("Sunday"), t!("Monday"), t!("Tuesday"), t!("Wednesday")];
    names[clock.div_euclid(DAY).rem_euclid(7) as usize]
}

/// The name of a month, 1 to 12, as it stands in a date.
pub(crate) fn month_name(month: u32) -> &'static str {
    let months = [
        t!("January|day"), t!("February|day"), t!("March|day"), t!("April|day"), t!("May|day"), t!("June|day"),
        t!("July|day"), t!("August|day"), t!("September|day"), t!("October|day"), t!("November|day"), t!("December|day"),
    ];
    months[month as usize - 1]
}

/// The day of a line, written out.
fn day_name(clock: i64) -> String {
    let (year, month, day) = ui::calendar_date(clock.max(0) as u64);
    let (month, name) = (month_name(month), weekday(clock));
    match i18n::language() {
        i18n::Lang::English => format!("{name}, {month} {day}, {year}"),
        i18n::Lang::Spanish => format!("{name}, {day} de {month} de {year}"),
        i18n::Lang::Russian => format!("{name}, {day} {month} {year} г."),
        i18n::Lang::Chinese => format!("{year}年{month}{day}日{name}"),
        _ => format!("{name} {day} {month} {year}"),
    }
}

/// When somebody wrote: the time today, with the day before that.
fn written(unix: u64, now: u64, clock: impl Fn(u64) -> i64) -> String {
    let at = clock(unix);
    let (hour, minute) = (at.rem_euclid(DAY) / 3600, at.rem_euclid(3600) / 60);
    let time = if i18n::language() == i18n::Lang::English {
        format!("{}:{minute:02} {}", if hour % 12 == 0 { 12 } else { hour % 12 }, if hour < 12 { "AM" } else { "PM" })
    } else {
        format!("{hour:02}:{minute:02}")
    };
    match clock(now).div_euclid(DAY) - at.div_euclid(DAY) {
        ..=0 => time,
        1 => t!("Yesterday, {time}", time = time),
        2..=5 => format!("{} {time}", weekday(at)),
        _ => format!("{}, {time}", ui::date(at.max(0) as u64)),
    }
}

/// The time of day when somebody wrote.
pub(super) fn time_of_day(unix: u64) -> String {
    written(unix, unix, local)
}

fn day_line(ui: &mut Ui, clock: i64) {
    ui.add_space(6.0);
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 18.0), Sense::hover());
    let color = hex(0x4f5257);
    let left = rect.left() + rect.width() * 0.2;
    let words = s::line(ui.painter(), pos2(left + 8.0, rect.center().y), Align::Min, &day_name(clock), w::font(10.0), color);
    let y = rect.center().y.floor();
    for (a, b) in [(rect.left(), left), (words.right() + 8.0, rect.right())] {
        if b > a {
            ui.painter().rect_filled(Rect::from_min_max(pos2(a, y), pos2(b, y + 1.0)), SQUARE, color.gamma_multiply(0.5));
        }
    }
    ui.add_space(6.0);
}

/// Picture, state, name and time over the messages of one person. What it
/// returns is the place of the picture and the name.
fn author(ui: &mut Ui, p: &Persona, time: u64, owner: bool) -> egui::Response {
    ui.add_space(16.0);
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::hover());
    let face = Rect::from_min_size(row.min + vec2(0.0, 2.0), Vec2::splat(22.0));
    let left = picture(ui, p, face, owner);
    let when = written(time, now(), local);
    let room = (row.right() - left - 90.0).max(40.0).min(480.0);
    let y = face.center().y;
    let name = cut(ui, main_name(p), w::font(14.0), room);
    let mut end = s::galley(ui.painter(), pos2(left, y), Align::Min, name, tone(p).name).right();
    if let Some(nick) = nickname(p) {
        let nick = cut(ui, &format!("({nick})"), w::font(14.0), (row.right() - end - 80.0).max(0.0));
        end = s::galley(ui.painter(), pos2(end + 4.0, y), Align::Min, nick, hex(0x555555)).right();
    }
    s::line(ui.painter(), pos2(end + 6.0, y + 1.5), Align::Min, &when, w::font(10.0), hex(0x555555));
    let resp = ui.interact(Rect::from_min_max(face.min, pos2(end, face.bottom())), ui.scope_id().with(("author", time, p.steam_id, row.top() as i32)), Sense::click());
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, p.display_name()));
    resp
}

/// Picture and state of an author. Returns where the name begins.
fn picture(ui: &Ui, p: &Persona, face: Rect, owner: bool) -> f32 {
    if !w::paint_cover(ui, face, &art::avatar(p.avatar_hash.as_deref()), SQUARE) {
        ui.painter().rect_filled(face, SQUARE, s::MENU);
    }
    if owner {
        ui.painter().circle_filled(face.min + vec2(1.0, 1.0), 7.0, hex(0x24272e));
        glyphs::paint(ui, Rect::from_center_size(face.min + vec2(1.0, 1.0), Vec2::splat(11.0)), glyphs::CROWN, hex(0xffbb00));
    }
    let bar = if p.in_game() { hex(0xa6df3d) } else if p.state == PersonaState::Offline { hex(0x636363) } else { hex(0x0295ca) };
    state_line(ui.painter(), Rect::from_min_size(face.right_top() + vec2(1.0, 0.0), vec2(2.0, 22.0)), bar, list::away(p));
    face.right() + 11.0
}

fn notice(ui: &mut Ui, text: &str) {
    let format = egui::TextFormat { line_height: Some(18.0), ..egui::TextFormat::simple(w::font(12.0), hex(0x5097b4)) };
    let mut job = egui::text::LayoutJob::single_section(text.to_owned(), format);
    job.wrap.max_width = ui.available_width() - 16.0;
    job.halign = Align::Max;
    let words = ui.painter().layout_job(job);
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), words.size().y + 3.0), Sense::hover());
    ui.painter().galley(pos2(rect.right() - 16.0, rect.top() + 1.5), words, Color32::PLACEHOLDER);
}

/// What the chat tells of a call, at the right in slanted letters.
fn told_of_call(ui: &mut Ui, text: &str) {
    let format = egui::TextFormat { line_height: Some(18.0), italics: true, ..egui::TextFormat::simple(w::font(14.0), hex(0x5097b4)) };
    let mut job = egui::text::LayoutJob::single_section(text.to_owned(), format);
    job.wrap.max_width = ui.available_width() - 44.0;
    job.halign = Align::Max;
    let words = ui.painter().layout_job(job);
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), words.size().y + 3.0), Sense::hover());
    ui.painter().galley(pos2(rect.right() - 44.0, rect.top()), words, Color32::PLACEHOLDER);
}

/// The place of a message under the name of who wrote it.
fn under_author(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    egui::Frame::new().inner_margin(Margin { left: 32, right: 16, top: 1, bottom: 2 }).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 2.0;
        add(ui);
    });
}

/// The history over the field. `parts` puts the messages in it. True while its
/// end is on screen.
fn history(ui: &mut Ui, id: Id, rect: Rect, typing: Option<String>, parts: impl FnOnce(&mut Ui)) -> bool {
    let reach = vec2(rect.width() * 0.5, rect.height() * 0.7) * std::f32::consts::SQRT_2;
    let light = rect.lerp_inside(vec2(0.5, 0.3));
    ui.painter().add(s::shaded(rect, 16, 16, 0.0, |at| {
        let d = ((at - light) / reach).length();
        if d < 0.5 { w::mix(hex(0x212329), hex(0x1e2025), d * 2.0) } else { w::mix(hex(0x1e2025), hex(0x1c1d22), d * 2.0 - 1.0) }
    }));
    let mut inner = ui.new_child(UiBuilder::new().id_salt(id).max_rect(rect));
    inner.set_clip_rect(rect.intersect(ui.clip_rect()));
    inner.spacing_mut().item_spacing = Vec2::ZERO;
    let area = ScrollArea::vertical().id_salt(id).auto_shrink(false).max_height(rect.height()).stick_to_bottom(true).show(&mut inner, |ui| {
        egui::Frame::new().inner_margin(Margin { left: 6, right: 0, top: 14, bottom: 14 }).show(ui, |ui| {
            ui.set_width(ui.available_width());
            parts(ui);
        });
    });
    end_shadows(ui.painter(), rect);
    if let Some(typing) = typing {
        let foot = Rect::from_min_max(pos2(rect.left(), rect.bottom() - 36.0), pos2(rect.right() - 14.0, rect.bottom()));
        w::gradient(ui.painter(), foot, Color32::TRANSPARENT, hex(0x1a1c21).gamma_multiply(0.9), false);
        let words = cut(ui, &typing, s::font_light(13.0), foot.width() - 20.0);
        s::galley(ui.painter(), pos2(foot.left() + 10.0, foot.bottom() - 11.0), Align::Min, words, hex(0x8097a1));
        ui.ctx().request_repaint_after(std::time::Duration::from_secs(1));
    }
    area.state.clamped_offset().y + area.inner_rect.height() >= area.content_size.y - 1.0
}

/// What a frame of a chat tells its window.
struct Seen {
    /// Where the messages are.
    messages: Rect,
    /// The end of them is on screen.
    end: bool,
    /// Who wrote them, with the places of the names.
    people: Vec<(Persona, egui::Response)>,
    /// Who is in a voice chat here, with the places of the names or pictures.
    voices: Vec<(Persona, egui::Response)>,
    /// The rows of the list of members.
    members: Vec<(Persona, egui::Response)>,
    /// Something was sent.
    sent: bool,
    /// A game to join, or a page to open.
    join: Option<Action>,
}

/// The entries that every message has: copy it, copy or open its links.
/// `copied`: see [`chat_render::copied`].
fn message_entries(rows: &mut menu::Rows, copied: String, text: &str, media: &[model::ChatMedia]) {
    if !copied.is_empty() && rows.item(t!("Copy")) {
        rows.ui().ctx().copy_text(copied);
    }
    for url in chat_render::collect_urls(text, media) {
        if rows.item(t!("Copy Link URL")) {
            rows.ui().ctx().copy_text(url.clone());
        }
        if rows.item(t!("Open in browser")) {
            crate::links::open_in_browser(&url);
        }
    }
}

/// The theme with the color that links have in a chat.
fn with_links(t: &Theme) -> Theme {
    Theme { accent: LINK, ..t.clone() }
}

/// The chat that a message belongs to, for what one can do with it.
enum Room<'a> {
    Friend(SteamId),
    Group { group: &'a ChatGroup, channel: ChatRoomId, perms: &'a model::ChatRoleActions },
}

/// A message of either kind of chat.
struct Said<'a> {
    from: SteamId,
    /// What tells it from the others.
    name: (u64, u32),
    raw: &'a str,
    parts: std::sync::Arc<[Piece]>,
    text: &'a str,
    media: &'a [model::ChatMedia],
    reactions: &'a [model::MessageReaction],
    invite: Option<&'a model::GameInvite>,
    group_invite: Option<&'a model::GroupInviteRef>,
    deleted: bool,
    /// It names me.
    calls_me: bool,
}

impl<'a> Said<'a> {
    fn by_friend(ctx: &egui::Context, m: &'a ChatMessage) -> Self {
        Self {
            from: m.from,
            name: (m.time, m.ordinal),
            raw: &m.raw,
            parts: chat_render::kept_parts(ctx, &m.raw, &m.text),
            text: &m.text,
            media: &m.media,
            reactions: &m.reactions,
            invite: m.invite.as_ref(),
            group_invite: m.group_invite.as_ref(),
            deleted: false,
            calls_me: false,
        }
    }

    fn in_group(ctx: &egui::Context, m: &'a GroupMessage) -> Self {
        Self {
            from: m.from,
            name: (m.time, m.ordinal),
            raw: &m.raw,
            parts: chat_render::kept_parts(ctx, &m.raw, &m.text),
            text: &m.text,
            media: &m.media,
            reactions: &m.reactions,
            invite: m.invite.as_ref(),
            group_invite: m.group_invite.as_ref(),
            deleted: m.deleted,
            calls_me: m.mentioned_me,
        }
    }

    /// Markup that Aurora does not draw leaves a message without anything.
    fn is_empty(&self) -> bool {
        self.parts.is_empty() && self.media.is_empty() && self.invite.is_none() && self.group_invite.is_none() && !self.deleted
    }

    fn is_deed(&self) -> bool {
        matches!(self.parts[..], [Piece::Me(_)]) && !self.deleted
    }

    fn mark(&self, notice: bool) -> Mark {
        Mark { from: self.from, time: self.name.0, notice, alone: self.invite.is_some() || self.group_invite.is_some(), deed: self.is_deed() }
    }
}

impl Room<'_> {
    fn react(&self, client: &impl Sender, m: &Said, (reaction_type, reaction, add): (i32, String, bool)) {
        let (timestamp, ordinal) = (m.name.0 as u32, m.name.1);
        client.send(match *self {
            Room::Friend(friend) => Command::UpdateFriendReaction { friend, timestamp, ordinal, reaction_type, reaction, add },
            Room::Group { group, channel, .. } => Command::UpdateGroupReaction { group_id: group.id, chat_id: channel, timestamp, ordinal, reaction_type, reaction, add },
        });
    }

    fn recipient(&self) -> ChatRecipient {
        match *self {
            Room::Friend(friend) => ChatRecipient::Friend(friend),
            Room::Group { group, channel, .. } => ChatRecipient::Group { group_id: group.id, chat_id: channel },
        }
    }

    fn may_delete(&self, state: &Client, m: &Said) -> bool {
        matches!(self, Room::Group { perms, .. } if perms.can_kick || m.from == state.steam_id)
    }
}

/// The message under the pointer, and the place of the buttons over it.
type Hot = ((u64, u32), Rect);

/// What the messages of a chat share while they are drawn.
struct Shown<'a, C> {
    id: Id,
    t: &'a Theme,
    /// The theme with the color of links.
    links: Theme,
    state: &'a Client,
    client: &'a C,
    room: Room<'a>,
    /// The place of the round button over the messages.
    round: Option<Rect>,
    /// The buttons that this frame shows over a message.
    bar: Cell<Option<Hot>>,
    /// The message to delete after a question.
    delete: Cell<Option<((u64, u32), SteamId)>>,
}

impl<'a, C: Sender> Shown<'a, C> {
    fn new(id: Id, t: &'a Theme, state: &'a Client, client: &'a C, room: Room<'a>, round: Option<Rect>) -> Self {
        Self { id, t, links: with_links(t), state, client, room, round, bar: Cell::new(None), delete: Cell::new(None) }
    }

    fn message_id(&self, name: (u64, u32)) -> Id {
        self.id.with(("message", name))
    }

    fn hot_id(&self) -> Id {
        self.id.with("hot-message")
    }

    /// The menu of a message.
    fn entries(&self, rows: &mut menu::Rows, m: &Said) {
        message_entries(rows, chat_render::copied(&m.parts, m.text, m.media, &self.state.persona(m.from).display_name()), m.text, m.media);
        rows.submenu(t!("React"), |rows| {
            let picked = rows.place(|ui| picker::contents(ui, self.t, self.state, self.client, false).inspect(|_| ui.close()));
            if let Some(reaction) = picked.and_then(|p| picker::toggled(m.reactions, &p)) {
                self.room.react(self.client, m, reaction);
            }
        });
        if m.from != self.state.steam_id && rows.item(t!("Report|steam")) {
            chat_report::ask(rows.ui().ctx(), self.state.steam_id, self.room.recipient(), m.from, (m.name.0 as u32, m.name.1));
        }
        if self.room.may_delete(self.state, m) && rows.item(t!("Delete|steam")) {
            self.delete.set(Some((m.name, m.from)));
        }
    }

    /// What a message says, with its cards and its reactions.
    fn said(&self, ui: &mut Ui, m: &Said, words: Color32, join: &mut Option<Action>) {
        let mine = m.from == self.state.steam_id;
        // The link of an invitation is in its card.
        let linked = m.invite.is_some() && m.text.contains("steam://run/");
        let resp = match &m.parts[..] {
            _ if linked => None,
            [Piece::Effect(name)] => effect(ui, self.state, m, name),
            parts => chat_render::render_message(ui, &self.links, self.state, parts, m.from, words),
        };
        if let Some(resp) = resp {
            menu::plain(&resp, |rows| self.entries(rows, m));
        }
        chat_render::render_media(ui, &self.links, m.media);
        ui.spacing_mut().item_spacing = CARD_SPACING;
        if let Some(invite) = m.invite {
            let to = match self.room {
                Room::Friend(friend) => self.state.persona(friend).display_name(),
                Room::Group { group, .. } => self.state.group_display_name(group),
            };
            game_invite::show(ui, self.t, self.state, &game_invite::Invited { invite, from: m.from, to, time: m.name.0, link: linked }, join);
        }
        if let Some(invite) = m.group_invite {
            group_chat::invite_card(ui, self.t, self.state, self.client, invite, mine, join);
        }
        let whose = match self.room {
            Room::Friend(friend) => Whose::Friend(friend),
            Room::Group { group, channel, .. } => Whose::Group { group_id: group.id, chat_id: channel, message: (m.name.0 as u32, m.name.1) },
        };
        if let Some(reaction) = picker::reactions(ui, self.t, self.state, self.client, m.reactions, &whose) {
            self.room.react(self.client, m, reaction);
        }
    }

    /// One message, on a lighter ground while the pointer is over it.
    fn message(&self, ui: &mut Ui, m: &Said, join: &mut Option<Action>, people: &mut Vec<(Persona, egui::Response)>) {
        let id = self.message_id(m.name);
        let ground = ui.painter().add(egui::Shape::Noop);
        let top = ui.cursor().top();
        let mine = m.from == self.state.steam_id;
        let words = if m.is_deed() { DEED } else if mine && matches!(self.room, Room::Group { .. }) { OWN_TEXT } else { TEXT };
        if m.deleted {
            under_author(ui, |ui| _ = ui.label(w::text(t!("Message Deleted"), 14.0, hex(0x2a687a)).italics()));
            return;
        }
        chat_render::with_ids(ui, id, |ui| {
            if m.is_deed() {
                let p = self.state.persona(m.from);
                let resp = deed(ui, &p, m.name.0, |ui| self.said(ui, m, words, join));
                people.push((p, resp));
            } else {
                under_author(ui, |ui| self.said(ui, m, words, join));
            }
        });

        let row = Rect::from_min_max(pos2(ui.max_rect().left(), top), pos2(ui.max_rect().right(), ui.cursor().top()));
        if m.calls_me {
            // A message that names me stands on a light ground.
            let rect = row.with_min_x(row.left() + 26.0);
            let light = |at: egui::Pos2| hex(0xda9500).gamma_multiply(0.22 * (1.0 - (at.x - rect.left()) / rect.width().max(1.0)));
            ui.painter().set(ground, egui::Shape::mesh(s::shaded(rect, 4, 1, 0.0, light)));
        }
        // The buttons lie over the message before too, which must not take the pointer from them.
        let hot = ui.data(|d| d.get_temp::<Hot>(self.hot_id()));
        let on_buttons = hot.is_some_and(|(_, buttons)| ui.rect_contains_pointer(buttons));
        let open = ["react", "more"].iter().any(|button| egui::Popup::is_id_open(ui.ctx(), menu::popup_id(id.with(button))));
        let on_round = self.round.is_some_and(|round| ui.rect_contains_pointer(round));
        let under_pointer = if on_buttons { hot.is_some_and(|(name, _)| name == m.name) } else { ui.rect_contains_pointer(row) && !on_round && !egui::Popup::is_any_open(ui.ctx()) };
        if !open && !under_pointer {
            return;
        }
        if !m.calls_me {
            ui.painter().set(ground, egui::Shape::rect_filled(row, SQUARE, hex(0x292c34)));
        }
        let wide = if self.room.may_delete(self.state, m) { 76.0 } else { 52.0 };
        let hot = (m.name, Rect::from_min_size(pos2(row.right() - 4.0 - wide, row.top() - 15.0), vec2(wide, 28.0)));
        self.bar.set(Some(hot));
        if under_pointer {
            ui.data_mut(|d| d.insert_temp::<Hot>(self.hot_id(), hot));
        }
    }

    /// The buttons over the message under the pointer: a reaction, deleting it
    /// where one may, and its menu. They lie over all else in `place`.
    fn buttons(&self, ui: &mut Ui, place: Rect, msgs: &[Said]) {
        let Some((name, bar)) = self.bar.take() else {
            // Where they were last must not bring them back.
            ui.data_mut(|d| d.remove::<Hot>(self.hot_id()));
            return;
        };
        let Some(m) = msgs.iter().find(|m| m.name == name) else { return };
        let id = self.message_id(name);
        let mut ui = ui.new_child(UiBuilder::new().id_salt("message-buttons").max_rect(place));
        ui.set_clip_rect(place.intersect(ui.clip_rect()));
        // What lies under them gets no click between them.
        ui.interact(bar, id.with("buttons"), Sense::click());
        let shadow = egui::Shadow { offset: [0, 10], blur: 32, spread: 0, color: Color32::from_black_alpha(0xab) };
        ui.painter().add(shadow.as_shape(bar, SQUARE));
        w::gradient(ui.painter(), bar, hex(0x3c4047), hex(0x33363d), false);
        let place = |n: f32| Rect::from_min_size(bar.min + vec2(4.0 + 24.0 * n, 4.0), Vec2::splat(20.0));
        let resp = ui.interact(place(0.0), id.with("react"), Sense::click());
        if let Some(reaction) = picker::add_button(&ui, self.t, self.state, self.client, place(0.0).expand(2.0), resp).and_then(|p| picker::toggled(m.reactions, &p)) {
            self.room.react(self.client, m, reaction);
        }
        let button = |n: f32, button: &str, glyph: glyphs::Glyph, name: &str| {
            let resp = ui.interact(place(n), id.with(button), Sense::click());
            resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, name));
            glyphs::paint(&ui, place(n), glyph, w::mix(hex(0x8492a4), Color32::WHITE, over(&ui, &resp)));
            s::focus(&ui, &resp, place(n), 2);
            hand(resp)
        };
        let may_delete = self.room.may_delete(self.state, m);
        if may_delete && button(1.0, "delete", glyphs::TRASH, t!("Delete|steam")).clicked() {
            self.delete.set(Some((name, m.from)));
        }
        menu::under(&button(if may_delete { 2.0 } else { 1.0 }, "more", glyphs::DOTS, t!("Options")), egui::RectAlign::BOTTOM_END, |rows| self.entries(rows, m));
    }
}

/// What somebody does: picture, name, words and time in one row. Returns the
/// place of the picture and the name.
fn deed(ui: &mut Ui, p: &Persona, time: u64, add: impl FnOnce(&mut Ui)) -> egui::Response {
    ui.add_space(4.0);
    let left = ui.max_rect().left();
    let top = ui.cursor().top();
    let face = Rect::from_min_size(pos2(left, top), Vec2::splat(22.0));
    let light = Rect::from_min_size(pos2(left, top), vec2(156.0, 22.0));
    // Clear at the left, brightest after 32 points, and gone after 156.
    let shine = |at: egui::Pos2| {
        let x = at.x - light.left();
        hex(0x163a3d).gamma_multiply(if x < 32.0 { x / 32.0 } else { 1.0 - (x - 32.0) / 124.0 })
    };
    ui.painter().add(s::shaded(light, 39, 1, 0.0, shine));
    let name_left = picture(ui, p, face, false);
    let room = ui.max_rect().right() - 16.0 - name_left;
    let name = cut(ui, main_name(p), w::font(14.0), (room * 0.5).min(480.0));
    let end = s::galley(ui.painter(), pos2(name_left, face.center().y), Align::Min, name, DEED).right();
    let when = ui.painter().layout_no_wrap(written(time, now(), local), w::font(10.0), hex(0x555555));
    let words = Rect::from_min_max(pos2(end + 4.0, top + 2.0), pos2((ui.max_rect().right() - 22.0 - when.size().x).max(end + 60.0), f32::INFINITY));
    let mut inner = ui.new_child(UiBuilder::new().id_salt(("deed", time)).max_rect(words));
    inner.spacing_mut().item_spacing.y = 2.0;
    add(&mut inner);
    let said = inner.min_rect();
    ui.painter().galley(pos2(said.right() + 6.0, face.center().y - when.size().y / 2.0 + 1.5), when, Color32::PLACEHOLDER);
    ui.allocate_rect(Rect::from_min_max(face.min, pos2(ui.max_rect().right(), said.bottom().max(face.bottom()) + 4.0)), Sense::hover());
    let resp = ui.interact(Rect::from_min_max(face.min, pos2(end, face.bottom())), ui.scope_id().with(("doer", time, p.steam_id, top as i32)), Sense::click());
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, p.display_name()));
    resp
}

/// Columns of a mesh over a box, narrow enough for the arcs of its corners.
pub(super) fn fine(rect: Rect) -> u32 {
    (rect.width() / 2.0).ceil().max(1.0) as u32
}

/// The ground of a box in the history, with Steam's light in its corner.
pub(super) fn box_light(rect: Rect, strength: f32) -> egui::Mesh {
    let light = rect.lerp_inside(vec2(0.2, 0.2));
    s::shaded(rect, fine(rect), 6, 8.0, |at| {
        let d = (at - light).length() / 256.0;
        if d < 0.5 { w::mix(hex(0x3d444e), hex(0x292c33), d * 2.0) } else { w::mix(hex(0x292c33), hex(0x24272e), d * 2.0 - 1.0) }.gamma_multiply(strength)
    })
}

/// The box that tells of a room effect, with the button that lets it fly again.
/// Steam draws nothing for one that it does not know, and so does this.
fn effect(ui: &mut Ui, state: &Client, m: &Said, name: &str) -> Option<egui::Response> {
    let told = effects::told(name, &state.persona(m.from).display_name())?;
    let button = t!("Replay effect");
    let wide = (ui.painter().layout_no_wrap(button.to_owned(), w::font(13.0), TEXT).size().x + 16.0).ceil();
    let room = ui.available_width().min(656.0);
    let mut job = egui::text::LayoutJob::simple(told, w::font(14.0), hex(0xb5bec8), (room - 32.0 - 38.0 - 8.0 - wide).max(60.0));
    job.wrap.break_anywhere = false;
    let words = ui.painter().layout_job(job);
    ui.add_space(8.0);
    let size = vec2((words.size().x + 32.0 + 38.0 + 24.0 + wide).clamp(300.0_f32.min(room), room), words.size().y.max(30.0) + 32.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, words.text()));
    ui.painter().add(box_light(rect, 0.5));
    effects::icon(ui, Rect::from_center_size(pos2(rect.left() + 31.0, rect.center().y), Vec2::splat(30.0)), name);
    ui.painter().galley(pos2(rect.left() + 54.0, rect.center().y - words.size().y / 2.0), words, TEXT);
    let place = Rect::from_center_size(pos2(rect.right() - 16.0 - wide / 2.0, rect.center().y), vec2(wide, 28.0));
    let mut inner = ui.new_child(UiBuilder::new().id_salt(("replay", m.name)).max_rect(place));
    // Steam lets five seconds pass before it can be pressed again.
    let (pressed, time) = (inner.scope_id().with("pressed"), ui.input(|i| i.time));
    let rests = ui.data(|d| d.get_temp::<f64>(pressed)).map(|at| 5.0 - (time - at)).filter(|rest| *rest > 0.0);
    if let Some(rest) = rests {
        ui.ctx().request_repaint_after(std::time::Duration::from_secs_f64(rest));
    }
    let again = inner.add_enabled_ui(rests.is_none(), |ui| s::button_sized(ui, button, s::Look::Grey, 28.0, 13.0, wide)).inner;
    if again.clicked() {
        ui.data_mut(|d| d.insert_temp(pressed, time));
        effects::again(ui, name);
    }
    ui.add_space(8.0);
    Some(resp)
}

// ---------- a chat with a friend ----------

/// Messages and entry field of a chat with a friend. `None`: not drawn.
/// `Some` holds what `community::chat_body` returns, a game to join.
#[allow(clippy::too_many_arguments)]
pub fn body(ui: &mut Ui, t: &Theme, state: &Client, client: &impl Sender, friend: SteamId, input: &mut String, height: f32, in_overlay: bool) -> Option<Option<Action>> {
    let join = with_friend(ui, t, state, client, friend, input, height, in_overlay, None).join;
    chat_report::show(ui.ctx(), t, state, client, Some(ChatRecipient::Friend(friend)));
    Some(join)
}

/// The bar of a voice chat stands over the messages while there is one.
/// `more`: there is a button over the messages for a group chat with this friend.
/// It is set to true by a click.
#[allow(clippy::too_many_arguments)]
fn with_friend(ui: &mut Ui, t: &Theme, state: &Client, client: &impl Sender, friend: SteamId, input: &mut String, height: f32, in_overlay: bool, more: Option<&mut bool>) -> Seen {
    let (whole, _) = ui.allocate_exact_size(vec2(ui.available_width(), height.max(80.0)), Sense::hover());
    let id = ui.scope_id().with(("steam-body", friend));
    let k = voice::over_chat(ui, id, state, friend);
    let (talks, mut join) = if k > 0.0 { voice::friend_bar(ui, whole.with_max_y(whole.top() + voice::OVER_CHAT), state, client, friend, k) } else { (None, None) };
    let all = whole.with_min_y((whole.top() + voice::OVER_CHAT * k).round());
    let loaded = state.chats.get(&friend);
    let msgs: Vec<Said> = loaded.into_iter().flatten().map(|m| Said::by_friend(ui.ctx(), m)).filter(|m| !m.is_empty()).collect();
    let field = entry(ui, id, all, input, true, ChatRecipient::Friend(friend), t, state, client, in_overlay, |_, _| {});
    if field.began {
        client.send(Command::Typing { to: friend });
    }
    let sent = field.send.is_some();
    if let Some(text) = field.send {
        client.send(Command::SendMessage { to: friend, text });
    }
    let typing = state.is_typing(friend).then(|| t!("{name} is typing a message...", name = state.persona(friend).display_name()));
    let messages = all.with_max_y(field.top);
    let round = Rect::from_min_size(pos2(messages.right() - 48.0, messages.top() + 8.0), Vec2::splat(32.0));
    let shown = Shown::new(id, t, state, client, Room::Friend(friend), more.is_some().then_some(round));
    let mut people = Vec::new();
    // What is told of calls stands between the messages.
    enum Row<'a, 'm> {
        Said(&'m Said<'a>),
        Call(u64, model::voice::CallLine),
    }
    let calls = state.call_lines.get(&friend).into_iter().flatten().map(|(time, line)| Row::Call(*time, *line));
    let mut rows: Vec<Row> = msgs.iter().map(Row::Said).chain(calls).collect();
    let time = |row: &Row| match row { Row::Said(m) => m.name.0, Row::Call(time, _) => *time };
    rows.sort_by_key(time);
    let mark = |row: &Row| match row { Row::Said(m) => m.mark(false), Row::Call(time, _) => Mark { from: 0, time: *time, notice: true, alone: false, deed: false } };
    let end = history(ui, id, messages, typing, |ui| {
        // At the top such a line would run under the button for a group chat.
        if more.is_some() && matches!(rows.first(), Some(Row::Call(..))) {
            ui.add_space(24.0);
        }
        for part in arrange(rows.iter().map(mark), now(), local) {
            match part {
                Part::Day(day) => day_line(ui, day),
                Part::Author(n) | Part::Message(n) | Part::Notice(n) => match (&rows[n], part) {
                    (Row::Said(m), Part::Author(_)) => {
                        let p = state.persona(m.from);
                        let resp = author(ui, &p, m.name.0, false);
                        people.push((p, resp));
                    }
                    (Row::Said(m), _) => shown.message(ui, m, &mut join, &mut people),
                    (Row::Call(_, line), _) => told_of_call(ui, &voice::told(state, friend, *line)),
                },
            }
        }
    });
    effects::follow(ui, id, messages, loaded.is_some(), msgs.iter().map(|m| (m.name, m.raw)));
    if let Some(more) = more {
        *more = add_another(ui, round);
    }
    shown.buttons(ui, messages, &msgs);
    voice::settle(ui, state, whole);
    Seen { messages, end, people, voices: talks.into_iter().collect(), members: Vec::new(), sent, join }
}

// ---------- the field ----------

struct Entered {
    /// Where the block with the field begins.
    top: f32,
    /// The first letter was written.
    began: bool,
    send: Option<String>,
}

/// The block at the foot of `all` with the field and its buttons. It grows with
/// the text, up to six lines. `over_field` may draw over the block.
#[allow(clippy::too_many_arguments)]
fn entry(ui: &mut Ui, id: Id, all: Rect, input: &mut String, allowed: bool, to: ChatRecipient, t: &Theme, state: &Client, client: &impl Sender, in_overlay: bool, over_field: impl FnOnce(&mut Ui, &mut String)) -> Entered {
    let lines_id = id.with("lines");
    let line = 18.0;
    let lines = ui.data(|d| d.get_temp::<f32>(lines_id)).unwrap_or(1.0);
    let high = 50.0 + line * (lines - 1.0);
    let block = all.with_min_y((all.bottom() - high - 14.0).max(all.top() + 20.0));
    ui.painter().rect_filled(block, SQUARE, BLOCK);
    let inside = Rect::from_min_max(block.min + vec2(6.0, 6.0), pos2(block.right() - if in_overlay { 6.0 } else { 24.0 }, block.bottom() - 8.0));
    // The buttons for emoticons and pictures at the right, in a hollow of their
    // own, and voice chat in another one.
    let talk = Rect::from_min_max(pos2(inside.right() - voice::beside_field(ui, id, state, &to), inside.bottom() - 50.0), inside.max);
    voice::toggle(ui, id, talk, state, client, &to);
    let hollow = Rect::from_min_size(pos2(talk.left() - 8.0 - 99.0, talk.top()), vec2(99.0, 50.0));
    let field = inside.with_max_x(hollow.left() - 8.0);
    for rect in [field, hollow] {
        ui.painter().rect_filled(rect, SQUARE, SUNK);
        sunk(ui, rect);
    }

    let before = input.len();
    let text = Rect::from_min_max(field.min + vec2(8.0, 0.0), pos2(field.right() - 54.0, field.bottom()));
    let field_id = id.with("field");
    // Enter sends, with Shift it begins a line.
    // A question over the chat has the keys.
    let free = ui.memory(|m| m.top_modal_layer().is_none());
    if allowed && free {
        outgoing::incoming(ui, state, to, field_id, all);
    }
    // The list of names over the field has the keys first.
    let names = if allowed && free { Completion::keys(ui, state, client, field_id, input) } else { Completion::default() };
    let send_key = free
        && ui.memory(|m| m.has_focus(field_id))
        && ui.input_mut(|i| {
            let before = i.events.len();
            i.events.retain(|e| !matches!(e, egui::Event::Key { key: Key::Enter, pressed: true, modifiers, .. } if modifiers.is_none()));
            i.events.len() < before
        });
    let mut inner = ui.new_child(UiBuilder::new().id_salt(field_id).max_rect(text));
    inner.set_clip_rect(field.shrink(1.0).intersect(ui.clip_rect()));
    let mut resp = None;
    inner.add_enabled_ui(allowed, |ui| {
        ScrollArea::vertical().id_salt(field_id).auto_shrink(false).max_height(text.height()).show(ui, |ui| {
            ui.add_space(16.0);
            let mut shown = String::new();
            let value = if allowed { &mut *input } else { &mut shown };
            let edit = egui::TextEdit::multiline(value)
                .id(field_id)
                .font(w::font(14.0))
                .text_color(hex(0xaaaaaa))
                .hint_text(if allowed { "" } else { t!("You are not allowed to write in this group.") })
                .frame(egui::Frame::NONE)
                .margin(0)
                .desired_rows(1)
                .desired_width(f32::INFINITY)
                .char_limit(LONGEST)
                .return_key(Some(egui::KeyboardShortcut::new(Modifiers::SHIFT, Key::Enter)));
            let out = edit.show(ui);
            let rows = (out.galley.rows.len() as f32).clamp(1.0, 6.0);
            if rows != lines {
                ui.data_mut(|d| d.insert_temp(lines_id, rows));
                ui.ctx().request_repaint();
            }
            resp = Some(out.response.response.with_edit_menu());
            ui.add_space(6.0);
        });
    });
    let resp = resp.expect("the field is always added");
    if allowed && free && (ui.data_mut(|d| d.remove_temp::<bool>(wants_field())).is_some() || !in_overlay && !is_untouched(ui.ctx()) && ui.memory(|m| m.focused().is_none()) && !egui::Popup::is_any_open(ui.ctx())) {
        resp.request_focus();
    }
    // The field is all of the hollow, not only the line in it.
    let around = ui.interact(field, id.with("around"), Sense::click());
    if allowed && around.clicked() {
        resp.request_focus();
    }

    let ready = allowed && !input.trim().is_empty();
    let send = Rect::from_min_size(pos2(field.right() - 48.0, field.bottom() - 48.0), Vec2::splat(46.0));
    let button = spot(ui, "send", send, t!("Submit"));
    if ready {
        ui.painter().add(s::shaded(send, 8, 8, 0.0, |p| {
            let along = ((p.x - send.left()) + (p.y - send.top())) / (send.width() + send.height());
            w::mix(hex(0x0056d6), hex(0x1a9fff), along / 0.6)
        }));
    } else {
        ui.painter().rect_filled(send, SQUARE, hex(0x24272b));
    }
    glyphs::paint(ui, Rect::from_center_size(send.center(), Vec2::splat(22.0)), glyphs::SEND, if ready { Color32::WHITE } else { hex(0x5f5f5f) });
    s::focus(ui, &button, send, SQUARE);
    let clicked = if ready { s::tip_under(hand(button), t!("Submit")).clicked() } else { false };

    let hollow_button = |ui: &Ui, id: &str, left: f32, glyph: glyphs::Glyph, name: &str| {
        let place = Rect::from_min_size(pos2(hollow.left() + left, hollow.top() + 2.0), Vec2::splat(46.0));
        let button = spot(ui, id, place, name);
        let k = if allowed { over(ui, &button) } else { 0.0 };
        ui.painter().rect_filled(place, SQUARE, w::mix(hex(0x2c3036), hex(0x3d424b), k));
        glyphs::paint(ui, Rect::from_center_size(place.center(), Vec2::splat(24.0)), glyph, w::mix(hex(0x8492a4), Color32::WHITE, k));
        s::focus(ui, &button, place, SQUARE);
        button
    };
    let faces = hollow_button(ui, "emoticons", 2.0, glyphs::SMILE, t!("Emoticon Picker"));
    let button = hollow_button(ui, "special", 49.0, glyphs::CLIP, t!("Send Special"));
    let mut picked = None;
    let mut command = None;
    if allowed {
        match picker::popup(&hand(faces).on_hover_text(t!("Emoticon Picker")), t, state, client, true) {
            Some(Picked::Emoticon(name)) => picker::insert(ui.ctx(), field_id, input, &format!(":{name}:"), None),
            Some(other) => {
                command = other.message();
                resp.request_focus();
            }
            None => {}
        }
        let button = hand(button).on_hover_text(t!("Send Special"));
        menu::under(&button, egui::RectAlign::TOP_END, |rows| {
            for (label, what) in [(t!("Upload an Image"), Attach::Image), (t!("Upload Last Screenshot"), Attach::LastScreenshot), (t!("Share Your Trade Offer URL"), Attach::TradeOfferUrl)] {
                if rows.item(label) {
                    picked = Some(what);
                }
            }
        });
    }
    let mut below = ui.new_child(UiBuilder::new().id_salt(id.with("attach")).max_rect(block));
    attach(&mut below, t, state, client, to, in_overlay, picked, field_id, input);
    outgoing::show(ui, t, state, client, to, field_id, pos2(block.left() + 16.0, block.bottom() - 88.0));
    if allowed {
        outgoing::drop_hint(ui, t, all);
        over_field(ui, input);
        command = names.show(ui, t, field_id, input, field).or(command);
    }

    let mut out = Entered { top: block.top(), began: before == 0 && !input.is_empty(), send: command };
    if (send_key || clicked) && ready {
        out.send = Some(input.trim().to_owned());
        input.clear();
        resp.request_focus();
    }
    out
}

/// The shadow of a hollow: dark at its edges.
pub(super) fn sunk(ui: &Ui, rect: Rect) {
    let (dark, clear) = (Color32::from_black_alpha(130), Color32::TRANSPARENT);
    let p = ui.painter();
    w::gradient(p, rect.with_max_y(rect.top() + 3.0), dark, clear, false);
    w::gradient(p, rect.with_min_y(rect.bottom() - 3.0), clear, dark, false);
    w::gradient(p, rect.with_max_x(rect.left() + 3.0), dark, clear, true);
    w::gradient(p, rect.with_min_x(rect.right() - 3.0), clear, dark, true);
}

// ---------- a chat with a group ----------

/// Picture, name and motto of a group, and its three buttons.
fn group_header(ui: &mut Ui, state: &Client, g: &ChatGroup, ui_state: &mut GroupUiState) {
    let saved = g.is_saved();
    let high = if saved { 67.0 } else { 45.0 };
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), high), Sense::hover());
    let p = ui.painter();
    w::gradient(p, rect.with_max_x(rect.left() + rect.width() * 0.8), FRONT, FRONT, true);
    w::gradient(p, rect.with_min_x(rect.left() + rect.width() * 0.8), FRONT, hex(0x2c3037), true);
    p.rect_filled(rect.with_min_y(rect.bottom() - 1.0), SQUARE, Color32::from_rgba_unmultiplied(0x17, 0x18, 0x1d, 0xbf));
    let size = if saved { 50.0 } else { 30.0 };
    let face = Rect::from_min_size(pos2(rect.left() + 10.0, rect.top() + (high - 1.0 - size) / 2.0), Vec2::splat(size));
    list::chat_picture(ui, state, g, face);
    let name = state.group_display_name(g);

    let may_invite = g.effective_permissions(steam_id_to_account(state.steam_id)).can_invite;
    let mut x = rect.right() - 4.0 - 16.0;
    let y = rect.center().y;
    let mut button = |ui: &Ui, id: &str, tip: &str, glyph: glyphs::Glyph, on: bool| {
        let at = Rect::from_center_size(pos2(x, y), Vec2::splat(32.0));
        x -= 36.0;
        let resp = spot(ui, id, at, tip);
        let color = if on { w::mix(hex(0x8b929a), Color32::WHITE, over(ui, &resp)) } else { hex(0x5c6575).gamma_multiply(0.5) };
        glyphs::paint(ui, at.shrink(6.0), glyph, color);
        s::focus(ui, &resp, at.shrink(2.0), 2);
        s::tip_under(if on { hand(resp) } else { resp }, tip).clicked() && on
    };
    if button(ui, "group-settings", t!("Manage group chat settings"), glyphs::COG, true) {
        ui_state.open_settings(g);
    }
    let tip = if may_invite { t!("Invite a friend here") } else { t!("You are not allowed to invite anyone to this group") };
    if button(ui, "group-invite", tip, glyphs::ADD_PERSON, may_invite) {
        ui_state.modal = Some(GroupModal::invite(g.id, ui_state.chat_id));
    }
    if button(ui, "group-notifications", t!("Manage notification settings"), glyphs::BELL, true) {
        ui_state.modal = Some(GroupModal::Notifications { group_id: g.id });
    }
    let left = face.right() + 8.0;
    let room = (x - left).max(40.0);
    let motto = !g.tagline.is_empty();
    let words = cut(ui, &name, w::font_medium(if saved { 22.0 } else { 18.0 }), room);
    s::galley(ui.painter(), pos2(left, y - if motto { 9.0 } else { 0.0 }), Align::Min, words, hex(0xcccccc));
    if motto {
        let words = cut(ui, &g.tagline, w::font(13.0), room);
        s::galley(ui.painter(), pos2(left, y + 13.0), Align::Min, words, s::TEXT_DIM);
    }
}

/// Channels, messages, entry field and members of a group chat, on a page or
/// in the overlay of a game: a channel that is drawn there counts as read.
#[allow(clippy::too_many_arguments)]
pub fn group(ui: &mut Ui, t: &Theme, state: &Client, client: &impl Sender, group: GroupChatId, ui_state: &mut GroupUiState, actions: &mut Vec<Action>, in_overlay: bool, height: f32) -> bool {
    let seen = with_group(ui, t, state, client, group, ui_state, actions, in_overlay, height);
    if let (Some(g), Some(channel)) = (state.chat_groups.get(&group), ui_state.chat_id) {
        group_chat::mark_channel(g, channel, actions);
        chat_report::show(ui.ctx(), t, state, client, Some(ChatRecipient::Group { group_id: group, chat_id: channel }));
    }
    for (p, resp) in seen.people {
        if p.steam_id != state.steam_id && hand(resp).clicked() {
            actions.push(Action::OpenChat(p.steam_id));
        }
    }
    // shortcut: a short menu, because a page lacks what the whole one works with. When it has a `Cx`, use `menu::person_in_chat` as the window does.
    for (p, resp) in seen.members {
        let Some(g) = state.chat_groups.get(&group) else { break };
        menu::plain(&resp, |rows| {
            if p.steam_id != state.steam_id && rows.item(t!("Send Message")) {
                actions.push(Action::OpenChat(p.steam_id));
            }
            rows.group();
            if rows.item(t!("View Profile")) {
                actions.push(Action::Navigate { page: "profile".into(), arg: Some(p.steam_id.to_string()) });
            }
            menu::moderation(rows, client, g, steam_id_to_account(state.steam_id), &p, &mut ui_state.modal);
        });
    }
    true
}

#[allow(clippy::too_many_arguments)]
fn with_group(ui: &mut Ui, t: &Theme, state: &Client, client: &impl Sender, group: GroupChatId, ui_state: &mut GroupUiState, actions: &mut Vec<Action>, in_overlay: bool, height: f32) -> Seen {
    let (all, _) = ui.allocate_exact_size(vec2(ui.available_width(), height.max(80.0)), Sense::hover());
    let Some(g) = state.chat_groups.get(&group) else {
        s::line(ui.painter(), all.center(), Align::Center, t!("Group chat closed"), w::font(14.0), s::TEXT_DIM);
        return Seen { messages: all, end: false, people: Vec::new(), voices: Vec::new(), members: Vec::new(), sent: false, join: None };
    };
    let channel = group_chat::follow_channel(state, client, g, ui_state);
    let perms = g.effective_permissions(steam_id_to_account(state.steam_id));
    // A chat without a name has one channel: Steam leaves out the column.
    let mut middle = all;
    let mut voices = Vec::new();
    if g.is_saved() || g.voice_channels().next().is_some() {
        let wide = if in_overlay || all.width() < 520.0 { 0.0 } else { CHANNELS_WIDE };
        if wide > 0.0 {
            middle.min.x += wide;
            voices = channels(ui, state, client, g, channel, perms.can_create_rename_delete_channel, ui_state, all.with_max_x(middle.left()));
        } else {
            middle.min.y += 32.0;
            channel_row(ui, g, channel, ui_state, all.with_max_y(middle.top()));
        }
    }
    let mut in_group = Vec::new();
    let with_members = !in_overlay && middle.width() > MEMBERS_WIDE + 240.0;
    if with_members {
        let column = middle.with_min_x(middle.right() - MEMBERS_WIDE);
        middle.max.x = column.left();
        in_group = members(ui, state, client, g, ui_state, actions, column);
    }

    let id = ui.scope_id().with(("steam-group", group, channel));
    let input = ui_state.drafts.entry((g.id, channel)).or_default();
    let field = entry(ui, id, middle, input, perms.can_chat, ChatRecipient::Group { group_id: g.id, chat_id: channel }, t, state, client, in_overlay, |ui, input| {
        suggestions(ui, t, state, g, perms.can_mention_all, input, middle);
    });
    let sent = field.send.is_some();
    if let Some(text) = field.send {
        client.send(Command::SendGroupMessage { group_id: g.id, chat_id: channel, text: group_chat::with_mentions(state, g, &text) });
    }
    let loaded = state.group_messages.get(&(g.id, channel));
    let (told, msgs): (Vec<_>, Vec<_>) = loaded.into_iter().flatten().map(|m| (m.server_msg.as_ref(), Said::in_group(ui.ctx(), m))).filter(|(told, m)| told.is_some() || !m.is_empty()).unzip();
    let messages = middle.with_max_y(field.top);
    let shown = Shown::new(id, t, state, client, Room::Group { group: g, channel, perms: &perms }, None);
    let mut people = Vec::new();
    let end = history(ui, id, messages, None, |ui| {
        if state.group_more_history.get(&(g.id, channel)) == Some(&true) && let Some(oldest) = msgs.first() {
            let link = ui.add(egui::Label::new(w::text(t!("Load older messages"), 12.0, LINK)).sense(Sense::click()));
            if hand(link).clicked() {
                client.send(Command::LoadGroupHistory { group_id: g.id, chat_id: channel, before: Some((oldest.name.0 as u32, oldest.name.1)) });
            }
        }
        if msgs.is_empty() {
            ui.label(w::text(t!("This channel has no messages yet."), 14.0, hex(0x898989)));
        }
        let marks = msgs.iter().zip(&told).map(|(m, told)| m.mark(told.is_some()));
        for part in arrange(marks, now(), local) {
            match part {
                Part::Day(day) => day_line(ui, day),
                Part::Author(n) => {
                    let p = state.persona(msgs[n].from);
                    let resp = author(ui, &p, msgs[n].name.0, g.owner_id == p.steam_id);
                    people.push((p, resp));
                }
                Part::Notice(n) => {
                    if let Some(told) = told[n] {
                        notice(ui, &group_chat::server_message_text(state, msgs[n].from, told));
                    }
                }
                Part::Message(n) => {
                    let mut join = None;
                    shown.message(ui, &msgs[n], &mut join, &mut people);
                    actions.extend(join);
                }
            }
        }
    });
    effects::follow(ui, id, messages, loaded.is_some(), msgs.iter().map(|m| (m.name, m.raw)));
    shown.buttons(ui, messages, &msgs);
    if let Some(((time, ordinal), from)) = shown.delete.take() {
        ui_state.modal = Some(GroupModal::ConfirmDelete { group_id: g.id, chat_id: channel, message: (time as u32, ordinal), name: state.persona(from).display_name() });
    }
    voice::settle(ui, state, all);
    Seen { messages, end, people, voices, members: in_group, sent, join: None }
}

/// The names that "@" offers, over the field.
fn suggestions(ui: &mut Ui, t: &Theme, state: &Client, g: &ChatGroup, all: bool, input: &mut String, place: Rect) {
    if !input.rsplit(char::is_whitespace).next().is_some_and(|word| word.starts_with('@')) {
        return;
    }
    let at = pos2(place.left() + 6.0, place.bottom() - 68.0);
    egui::Area::new(ui.scope_id().with("mentions")).order(egui::Order::Foreground).pivot(Align2::LEFT_BOTTOM).fixed_pos(at).show(ui.ctx(), |ui| {
        ui.set_max_width((place.width() - 40.0).max(120.0));
        egui::Frame::new().fill(hex(0x3c4047)).inner_margin(6).show(ui, |ui| group_chat::mention_suggestions(ui, t, state, g, all, input));
    });
}

/// The column with the channels. Returns who is in those for voice.
#[allow(clippy::too_many_arguments)]
fn channels(ui: &mut Ui, state: &Client, client: &impl Sender, g: &ChatGroup, front: ChatRoomId, can_manage: bool, ui_state: &mut GroupUiState, rect: Rect) -> Vec<(Persona, egui::Response)> {
    let mut voices = Vec::new();
    ui.painter().rect_filled(rect, SQUARE, hex(0x1e2025));
    let mut inner = ui.new_child(UiBuilder::new().id_salt("channels").max_rect(rect));
    inner.set_clip_rect(rect.intersect(ui.clip_rect()));
    inner.spacing_mut().item_spacing = Vec2::ZERO;
    let mut rooms: Vec<_> = g.rooms.iter().collect();
    rooms.sort_by_key(|r| (r.voice_allowed, r.sort_order, r.id));
    let texts = rooms.iter().filter(|r| !r.voice_allowed).count();
    ScrollArea::vertical().id_salt("channels").auto_shrink(false).show(&mut inner, |ui| {
        ui.add_space(6.0);
        let (title, tip) = if can_manage { (t!("Add Text Channel"), t!("Create new text channel")) } else { (t!("Text Channel"), t!("Your roles in this group chat do not let you create channels")) };
        if channel_title(ui, title, tip, can_manage) {
            ui_state.modal = Some(GroupModal::CreateChannel { group_id: g.id, name: String::new(), allow_voice: false });
        }
        for room in rooms.iter().filter(|r| !r.voice_allowed) {
            let name = channel_name(&room.name);
            let (row, resp) = ui.allocate_exact_size(vec2(ui.available_width() - 14.0, 30.0), Sense::click());
            resp.widget_info(|| WidgetInfo::selected(Role::Button, true, room.id == front, name));
            let here = room.id == front;
            if here {
                ui.painter().rect_filled(row.with_max_x(row.right() + 14.0), SQUARE, FRONT);
            }
            let lit = here || resp.hovered();
            glyphs::paint(ui, Rect::from_center_size(pos2(row.left() + 26.0, row.center().y), Vec2::splat(16.0)), glyphs::CHANNEL, if lit { Color32::WHITE } else { hex(0x686e73) });
            let words = cut(ui, name, w::font(14.0), row.width() - 70.0);
            s::galley(ui.painter(), pos2(row.left() + 44.0, row.center().y), Align::Min, words, if lit { Color32::WHITE } else { hex(0x7c8287) });
            if room.unread_badge() > 0 {
                list::count(ui.painter(), pos2(row.right() - 10.0, row.center().y), room.unread_badge() as usize);
            }
            s::focus(ui, &resp, row.shrink(2.0), SQUARE);
            if can_manage {
                menu::plain(&resp, |rows| {
                    if rows.item(t!("Rename channel…")) {
                        ui_state.modal = Some(GroupModal::RenameChannel { group_id: g.id, chat_id: room.id, name: name.to_owned() });
                    }
                    if texts > 1 && rows.item(t!("Delete Channel|steam")) {
                        ui_state.modal = Some(GroupModal::ConfirmDeleteChannel { group_id: g.id, chat_id: room.id });
                    }
                });
            }
            if hand(resp).clicked() {
                ui_state.chat_id = Some(room.id);
                ui.data_mut(|d| d.insert_temp(wants_field(), true));
            }
        }
        ui.add_space(12.0);
        voice::add_channel(ui, state, client, g.id);
        for room in rooms.iter().filter(|r| r.voice_allowed) {
            voices.extend(voice::channel(ui, state, client, g, room, ui_state, false));
        }
        ui.add_space(32.0);
    });
    // The column throws a shadow on the messages.
    w::gradient(ui.painter(), Rect::from_min_size(rect.right_top(), vec2(10.0, rect.height())), Color32::from_black_alpha(40), Color32::TRANSPARENT, true);
    voices
}

fn channel_name(name: &str) -> &str {
    if name.trim().is_empty() { t!("Home channel") } else { name }
}

/// The title over a kind of channels, which makes a new one. `on`: one may.
pub(super) fn channel_title(ui: &mut Ui, title: &str, tip: &str, on: bool) -> bool {
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width() - 14.0, 30.0), Sense::hover());
    let words = cut(ui, title, w::font(14.0), row.width() - 12.0);
    let place = Rect::from_min_size(pos2(row.left() + 12.0, row.top() + 3.0), vec2(words.size().x, 24.0));
    let resp = spot(ui, title, place, title);
    let k = if on { over(ui, &resp) } else { 0.0 };
    s::galley(ui.painter(), pos2(place.left(), row.center().y), Align::Min, words, w::mix(hex(0x7a8d99), hex(0xa3bdce), k));
    s::focus(ui, &resp, place, 2);
    s::tip_under(if on { hand(resp) } else { resp }, tip).clicked() && on
}

/// The channels side by side, where there is no room for the column.
fn channel_row(ui: &mut Ui, g: &ChatGroup, front: ChatRoomId, ui_state: &mut GroupUiState, rect: Rect) {
    ui.painter().rect_filled(rect, SQUARE, hex(0x1e2025));
    let mut inner = ui.new_child(UiBuilder::new().id_salt("channel-row").max_rect(rect.shrink2(vec2(6.0, 4.0))));
    inner.set_clip_rect(rect.intersect(ui.clip_rect()));
    let style = inner.spacing_mut();
    style.item_spacing.x = 4.0;
    (style.scroll.floating_width, style.scroll.floating_allocated_width) = (0.0, 0.0);
    ScrollArea::horizontal().id_salt("channel-row").auto_shrink(false).show(&mut inner, |ui| {
        ui.horizontal(|ui| {
            for room in g.text_channels() {
                let unread = room.unread_badge();
                let name = channel_name(&room.name);
                let label = if unread > 0 { format!("{name} ({unread})") } else { name.to_owned() };
                if s::chip(ui, &label, None, room.id == front, None).clicked() {
                    ui_state.chat_id = Some(room.id);
                    ui.data_mut(|d| d.insert_temp(wants_field(), true));
                }
            }
        });
    });
}

/// The column with who is in the group. Returns the rows that are in sight.
#[allow(clippy::too_many_arguments)]
fn members(ui: &mut Ui, state: &Client, client: &impl Sender, g: &ChatGroup, ui_state: &mut GroupUiState, actions: &mut Vec<Action>, rect: Rect) -> Vec<(Persona, egui::Response)> {
    let mut rows = Vec::new();
    ui.painter().rect_filled(rect, SQUARE, hex(0x1d1f24));
    ui.painter().rect_filled(rect.with_max_x(rect.left() + 1.0), SQUARE, BLOCK);
    let mut inner = ui.new_child(UiBuilder::new().id_salt("members").max_rect(rect.with_min_x(rect.left() + 1.0)));
    inner.set_clip_rect(rect.intersect(ui.clip_rect()));
    inner.spacing_mut().item_spacing = Vec2::ZERO;
    let ui = &mut inner;
    let top = Rect::from_min_size(rect.min + vec2(9.0, 8.0), vec2(rect.width() - 18.0, 26.0));
    ui.scope_builder(UiBuilder::new().max_rect(top), |ui| s::search(ui, &mut ui_state.member_filter, t!("Search members"), top.width(), 26.0));
    let query = ui_state.member_filter.trim().to_lowercase();
    let found = group_chat::search_members(state, client, g, ui_state, &query);
    let place = rect.with_min_y(top.bottom() + 4.0);
    let mut below = ui.new_child(UiBuilder::new().id_salt("member-list").max_rect(place));
    below.set_clip_rect(place.intersect(ui.clip_rect()));
    if !ui.rect_contains_pointer(place) {
        below.visuals_mut().widgets.inactive.bg_fill = Color32::TRANSPARENT;
    }
    ScrollArea::vertical().id_salt("member-list").auto_shrink(false).show(&mut below, |ui| {
        if let Some(found) = found {
            for p in &found {
                rows.extend(member(ui, state, None, p, actions));
            }
            return;
        }
        let mut people: Vec<(i32, Persona)> = g.members.iter().map(|m| (m.rank, state.persona(m.steam_id))).filter(|(_, p)| query.is_empty() || p.display_name().to_lowercase().contains(&query)).collect();
        people.sort_by_cached_key(|(_, p)| (list::rank(p), p.steam_id));
        // Steam puts together who plays the same game, then the others.
        let mut games: HashMap<model::AppId, usize> = HashMap::new();
        people.iter().filter_map(|(_, p)| p.game_app_id).for_each(|app| *games.entry(app).or_default() += 1);
        let mut shared: Vec<_> = games.into_iter().filter(|(_, n)| *n > 1).map(|(app, n)| (std::cmp::Reverse(n), state.app_name(app).unwrap_or_default().to_owned(), app)).collect();
        shared.sort();
        let mut seen = HashSet::new();
        let mut section = |ui: &mut Ui, title: &str, of: Vec<&(i32, Persona)>, seen: &mut HashSet<SteamId>| {
            if of.is_empty() {
                return;
            }
            let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 36.0), Sense::hover());
            let words = cut(ui, title, w::font(14.0), row.width() - 50.0);
            let end = s::galley(ui.painter(), pos2(row.left() + 11.0, row.top() + 20.0), Align::Min, words, list::GROUP).right();
            s::line(ui.painter(), pos2(end + 8.0, row.top() + 20.0), Align::Min, &format!("({})", of.len()), w::font(12.0), hex(0x666666));
            for (rank, p) in of {
                seen.insert(p.steam_id);
                rows.extend(member(ui, state, Some(*rank), p, actions));
            }
        };
        for (_, name, app) in shared {
            section(ui, &name, people.iter().filter(|(_, p)| p.game_app_id == Some(app)).collect(), &mut seen);
        }
        let is_on = |p: &Persona| p.in_game() || p.state != PersonaState::Offline;
        let on: Vec<_> = people.iter().filter(|(_, p)| is_on(p) && !seen.contains(&p.steam_id)).collect();
        section(ui, t!("Group members"), on, &mut seen);
        let off: Vec<_> = people.iter().filter(|(_, p)| !is_on(p)).collect();
        section(ui, t!("Offline"), off, &mut seen);
        if g.virtualized_members {
            ui.add_space(6.0);
            ui.label(w::text(t!("Showing {n} members · search for more", n = g.members.len()), 11.0, hex(0x666666)));
        }
    });
    rows
}

/// One member. Nothing for a row out of sight, unless its menu is open.
fn member(ui: &mut Ui, state: &Client, rank: Option<i32>, p: &Persona, actions: &mut Vec<Action>) -> Option<(Persona, egui::Response)> {
    let (all, _) = ui.allocate_exact_size(vec2(ui.available_width() - 14.0, 44.0), Sense::hover());
    let row = all.with_max_y(all.top() + 42.0);
    let id = ui.scope_id().with(("member", p.steam_id));
    if !ui.is_rect_visible(all) && !egui::Popup::is_id_open(ui.ctx(), menu::popup_id(id)) {
        return None;
    }
    let resp = ui.interact(row, id, Sense::click());
    let name = p.display_name();
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, &name));
    let lit = resp.hovered() || egui::Popup::is_id_open(ui.ctx(), menu::popup_id(id));
    if lit {
        ui.painter().rect_filled(row, SQUARE, Color32::from_rgba_unmultiplied(0x24, 0x34, 0x40, 0x4d));
    }
    let y = row.center().y;
    let x = list::picture(ui, p, row.left(), y, lit);
    if rank.is_some_and(|r| r >= 50) {
        glyphs::paint(ui, Rect::from_center_size(pos2(row.left() + 4.0, y - 13.0), Vec2::splat(12.0)), glyphs::CROWN, hex(0xffbb00));
    }
    let faint = if list::away(p) && !p.in_game() { 0.5 } else { 1.0 };
    let words = name_line(ui, p, w::font(13.0), tone(p).name.gamma_multiply(faint), row.right() - x - 14.0);
    let end = s::galley(ui.painter(), pos2(x, y - 6.0), Align::Min, words, tone(p).name).right();
    let line = cut(ui, &list::state_word(state, p), w::font(12.0), row.right() - x);
    s::galley(ui.painter(), pos2(x, y + 10.0), Align::Min, line, tone(p).line.gamma_multiply(faint));
    if lit || resp.has_focus() {
        s::arrow_down(ui.painter(), pos2(end + 9.0, y - 6.0), tone(p).line);
    }
    s::focus(ui, &resp, row.shrink(2.0), SQUARE);
    if p.steam_id != state.steam_id && (resp.double_clicked() || resp.has_focus() && ui.input(|i| i.key_pressed(Key::Enter))) {
        actions.push(Action::OpenChat(p.steam_id));
    }
    Some((p.clone(), resp))
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::friends::bench::{self, friend, place};
    use ChatTarget::{Friend, Group};

    #[test]
    fn tabs_follow_the_chat_in_front() {
        let (mut tabs, mut front) = (vec![Friend(1), Group(7), Friend(2)], Some(Group(7)));
        follow(&mut tabs, &mut front, false, |_| true);
        assert_eq!((tabs.len(), front), (3, Some(Group(7))));
        // Steam removed me from the group: the chat after it comes to the front.
        follow(&mut tabs, &mut front, false, |_| false);
        assert_eq!((&tabs[..], front), (&[Friend(1), Friend(2)][..], Some(Friend(2))));
        // Chosen elsewhere, for instance in Aurora's own list before the theme
        // changed: it counts only while the list is open.
        front = Some(Friend(9));
        follow(&mut tabs, &mut front, false, |_| true);
        assert_eq!(front, Some(Friend(1)));
        front = Some(Friend(9));
        follow(&mut tabs, &mut front, true, |_| true);
        assert_eq!((tabs.len(), front), (3, Some(Friend(9))));

        close(&mut tabs, &mut front, Friend(1));
        assert_eq!(front, Some(Friend(9)));
        close(&mut tabs, &mut front, Friend(9));
        assert_eq!(front, Some(Friend(2)));
        close(&mut tabs, &mut front, Friend(2));
        assert_eq!((tabs.len(), front), (0, None));
    }

    fn mark(from: SteamId, time: u64) -> Mark {
        Mark { from, time, notice: false, alone: false, deed: false }
    }

    #[test]
    fn messages_stand_in_blocks_under_their_day() {
        use Part::*;
        const D: u64 = DAY as u64;
        let now = 10 * D + 5_000;
        let utc = |t: u64| t as i64;
        let order = |marks: Vec<Mark>| arrange(marks.into_iter(), now, utc);
        // The same author within five minutes, then after six, then somebody else.
        let today = 10 * D;
        assert_eq!(order(vec![mark(1, today), mark(1, today + 300), mark(1, today + 660), mark(2, today + 661)]), [Author(0), Message(0), Message(1), Author(2), Message(2), Author(3), Message(3)]);
        // An older history begins with its day and ends with today.
        assert_eq!(order(vec![mark(1, 8 * D), mark(1, 9 * D)]), [Day(8 * DAY), Author(0), Message(0), Day(9 * DAY), Author(1), Message(1), Day(10 * DAY)]);
        // Midnight ends a block, also within the five minutes.
        assert_eq!(order(vec![mark(1, today - 10), mark(1, today + 10)]), [Day(9 * DAY), Author(0), Message(0), Day(10 * DAY), Author(1), Message(1)]);
        // The clock of the wall counts, not that of Greenwich.
        let ahead = arrange([mark(1, today - 10), mark(1, today + 10)].into_iter(), now, |t| t as i64 + 3_600);
        assert_eq!(ahead, [Author(0), Message(0), Message(1)]);
        // An invitation and what the server says stand alone.
        let invite = Mark { alone: true, ..mark(1, today + 1) };
        let told = Mark { notice: true, ..mark(1, today + 2) };
        assert_eq!(order(vec![mark(1, today), invite, told, mark(1, today + 3)]), [Author(0), Message(0), Author(1), Message(1), Notice(2), Author(3), Message(3)]);
        // "/me" has the name in its own row, so words after it need one again.
        let deed = |time| Mark { deed: true, ..mark(1, time) };
        assert_eq!(order(vec![deed(today), deed(today + 1), mark(1, today + 2), deed(today + 3), mark(1, today + 4)]), [Message(0), Message(1), Author(2), Message(2), Message(3), Message(4)]);
        assert_eq!(order(vec![]), []);
    }

    #[test]
    fn times_are_told_by_their_distance() {
        let utc = |t: u64| t as i64;
        // Sunday, 27 December 2026, 15:05.
        let now = 1_798_383_900;
        assert_eq!(day_name(now as i64), "Sunday, December 27, 2026");
        assert_eq!(written(now - 60, now, utc), "3:04 PM");
        assert_eq!(written(now - 86_400, now, utc), "Yesterday, 3:05 PM");
        assert_eq!(written(now - 3 * 86_400, now, utc), "Thursday 3:05 PM");
        assert_eq!(written(now - 40 * 86_400, now, utc), "17 Nov 2026, 3:05 PM");
        assert_eq!(written(now - 15 * 3_600, now, utc), "12:05 AM");
    }

    struct Bench {
        egui: egui::Context,
        theme: Theme,
        state: Client,
        sent: std::cell::RefCell<Vec<String>>,
        input: String,
        time: f64,
    }

    struct Into<'a>(&'a std::cell::RefCell<Vec<String>>);

    impl Sender for Into<'_> {
        fn send(&self, cmd: Command) {
            self.0.borrow_mut().push(format!("{cmd:?}"));
        }
    }

    impl Bench {
        fn new() -> Self {
            let egui = egui::Context::default();
            egui_extras::install_image_loaders(&egui);
            ui::install_fonts(&egui);
            let theme = Theme { widget_style: ui::WidgetStyle::Steam, ..Theme::nevko() };
            theme.apply(&egui);
            let mut state = Client { steam_id: 1, ..Default::default() };
            state.personas.insert(1, friend(1, "Me", PersonaState::Online, None));
            state.personas.insert(2, friend(2, "Wren", PersonaState::Online, None));
            Self { egui, theme, state, sent: Default::default(), input: String::new(), time: 0.0 }
        }

        fn run(&mut self, size: Vec2, events: Vec<egui::Event>, add: impl FnOnce(&mut Ui, &Theme, &Client, &Into, &mut String)) -> Vec<(String, Rect)> {
            settings_window::texts(&self.shapes(size, events, add))
        }

        fn shapes(&mut self, size: Vec2, events: Vec<egui::Event>, add: impl FnOnce(&mut Ui, &Theme, &Client, &Into, &mut String)) -> Vec<egui::epaint::ClippedShape> {
            self.time += 0.1;
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, size)), time: Some(self.time), events, ..Default::default() };
            let mut add = Some(add);
            let mut out = self.egui.clone().run_ui(input, |ui| {
                if let Some(add) = add.take() {
                    add(ui, &self.theme, &self.state, &Into(&self.sent), &mut self.input);
                }
            });
            out.textures_delta.clear();
            out.shapes
        }

        fn click(&mut self, size: Vec2, pos: egui::Pos2, button: PointerButton) {
            for events in [vec![egui::Event::PointerMoved(pos)], vec![], pressed(pos, button, true), pressed(pos, button, false), vec![], vec![]] {
                self.chat(size, events);
            }
        }

        /// The account owns these emoticons.
        fn owns(&mut self, names: &[&str]) {
            let owned = |name: &&str| model::chat::Owned { name: name.to_string(), ..Default::default() };
            self.state.emoticons = Some(model::chat::Emoticons { emoticons: names.iter().map(owned).collect(), ..Default::default() });
        }

        fn chat(&mut self, size: Vec2, events: Vec<egui::Event>) -> Vec<(String, Rect)> {
            self.run(size, events, |ui, t, state, client, input| {
                let before = ui.cursor().top();
                assert!(body(ui, t, state, client, 2, input, size.y, false).is_some());
                assert!(ui.cursor().top() - before <= size.y.max(80.0) + ui.spacing().item_spacing.y, "it takes the height it was given");
            })
        }
    }

    fn pressed(pos: egui::Pos2, button: PointerButton, pressed: bool) -> Vec<egui::Event> {
        vec![egui::Event::PointerButton { pos, button, pressed, modifiers: Modifiers::NONE }]
    }

    fn key(key: Key, modifiers: Modifiers) -> Vec<egui::Event> {
        vec![egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers }]
    }

    /// The bar with the buttons over a message, and its place among all that is painted.
    fn buttons_in(shapes: &[egui::epaint::ClippedShape]) -> Option<(usize, Rect)> {
        let of = |s: &egui::epaint::ClippedShape| if let egui::Shape::Mesh(m) = &s.shape { Some(m.calc_bounds()).filter(|r| r.height() == 28.0 && [52.0, 76.0].contains(&r.width())) } else { None };
        shapes.iter().enumerate().find_map(|(n, s)| of(s).map(|rect| (n, rect)))
    }

    fn button(bar: Rect, n: usize) -> egui::Pos2 {
        bar.min + vec2(14.0 + 24.0 * n as f32, 14.0)
    }

    fn message(from: SteamId, text: &str, time: u64) -> ChatMessage {
        ChatMessage::new(2, from, text, (time, 0))
    }

    #[test]
    fn a_chat_shows_its_messages_and_sends_with_enter() {
        let mut b = Bench::new();
        let at = now();
        b.state.chats.insert(2, vec![message(2, "hello", at - 20), message(2, "are you there?", at - 10), message(1, "yes", at - 5)]);
        let size = vec2(740.0, 600.0);
        b.chat(size, vec![]);
        let texts = b.chat(size, vec![]);
        let left = |text: &str| texts.iter().find(|t| t.0 == text).unwrap_or_else(|| panic!("no {text} in {texts:?}")).1.left();
        assert_eq!((left("hello").round(), left("are you there?").round()), (38.0, 38.0), "32 points after the edge of 6");
        assert_eq!(texts.iter().filter(|t| t.0 == "Wren").count(), 1, "one name for a block");
        b.chat(size, vec![egui::Event::Text("on my way".into())]);
        assert_eq!(b.input, "on my way", "the field has the keyboard");
        let key = |modifiers| egui::Event::Key { key: Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers };
        b.chat(size, vec![key(Modifiers::SHIFT)]);
        assert_eq!(b.input, "on my way\n");
        b.chat(size, vec![key(Modifiers::NONE)]);
        assert_eq!(b.input, "");
        assert_eq!(b.sent.take(), ["Typing { to: 2 }", "SendMessage { to: 2, text: \"on my way\" }"].map(|s| s.to_owned()).to_vec());
        // Nothing but spaces is not sent.
        b.chat(size, vec![egui::Event::Text("  ".into())]);
        b.chat(size, vec![key(Modifiers::NONE)]);
        assert_eq!(b.sent.take().iter().filter(|c| c.starts_with("SendMessage")).count(), 0);
        for size in [vec2(400.0, 300.0), vec2(60.0, 40.0)] {
            b.chat(size, vec![]);
        }
    }

    #[test]
    fn only_the_cards_in_sight_ask_the_store_a_few_at_a_time() {
        use crate::builtin::chat_cards::{self, tests::asked};
        // Nobody drives this runtime, so nothing goes out and no question ends.
        let runtime = Box::leak(Box::new(tokio::runtime::Builder::new_current_thread().build().unwrap()));
        chat_cards::init(runtime.handle().clone());
        let mut b = Bench::new();
        let at = now();
        b.state.chats.insert(2, (0..100).map(|n| message(2, &format!("https://store.steampowered.com/app/{}/", 700_000 + n), at - 1000 + n)).collect());
        // Cards of other tests may be among them, and end between two frames.
        let full = (0..100).any(|n| {
            b.chat(vec2(740.0, 600.0), vec![]);
            n > 4 && asked().len() == 4
        });
        assert!(full, "{:?}", asked());
        let far = asked().into_iter().find(|app| (700_000..700_094).contains(app));
        assert_eq!(far, None, "the chat is at its end");
    }

    #[test]
    fn a_call_stands_over_the_messages_and_between_them() {
        use model::voice::{CallLine, VoiceState};
        let mut b = Bench::new();
        let at = now();
        b.state.friends.insert(2, Relationship::Friend);
        b.state.voice_ready = true;
        b.state.chats.insert(2, vec![message(2, "before", at - 30), message(2, "after", at - 10)]);
        let size = vec2(740.0, 600.0);
        let still = |b: &mut Bench| (0..8).map(|_| b.chat(size, vec![])).last().unwrap();
        let first = place(&still(&mut b), "before").top();
        b.state.call_lines.insert(2, vec![(at - 20, CallLine::Calls), (at - 5, CallLine::EndedBy(2))]);
        let texts = still(&mut b);
        let y = |text: &str| place(&texts, text).center().y;
        let called = "Wren started a voice chat. Me has not joined yet.";
        assert!(y("before") < y(called) && y(called) < y("after") && y("after") < y("Wren has ended voice chat."), "{texts:?}");
        assert!((place(&texts, called).right() - (740.0 - 44.0)).abs() < 2.0, "{:?}", place(&texts, called));
        assert_eq!(texts.iter().filter(|t| t.0 == "Wren").count(), 2, "such a line ends a block");
        // The bar takes 40 points from the messages.
        b.state.voice = VoiceState { incoming: vec![2], ..Default::default() };
        let texts = still(&mut b);
        assert_eq!(place(&texts, "before").top() - first, 40.0);
        b.sent.take();
        b.click(size, place(&texts, "Start Talking").center(), PointerButton::Primary);
        assert_eq!(b.sent.take(), ["Voice(Accept(2))"]);
        // The tab tells of it too, also in front.
        let state = State { read: true, ..Default::default() };
        assert!(state.unread(&b.state, Friend(2), true));
    }

    fn call(friend: SteamId) -> model::voice::VoiceState {
        use model::voice::{Call, CallPhase, CallTarget, VoiceState};
        let call = Call { target: CallTarget::Friend(friend), phase: CallPhase::Connecting, people: vec![], muted: false, deaf: false, mic_problem: None, speaker_problem: None, mine: true, agreed: false, again: false, left: false };
        VoiceState { call: Some(call), ..Default::default() }
    }

    #[test]
    fn a_double_click_on_the_button_for_a_call_only_calls() {
        let size = vec2(740.0, 650.0);
        // The buttons of a call grow to the left, so another one comes under the pointer.
        let (toggle, door) = (pos2(716.0 - 25.0, 650.0 - 33.0), pos2(716.0 - 115.0, 650.0 - 33.0));
        for later in 0..4 {
            let mut b = Bench::new();
            b.state.friends.insert(2, Relationship::Friend);
            b.state.voice_ready = true;
            let click = |b: &mut Bench, at| {
                b.chat(size, pressed(at, PointerButton::Primary, true));
                b.chat(size, pressed(at, PointerButton::Primary, false));
                b.sent.take()
            };
            let wait = |b: &mut Bench, frames| (0..frames).for_each(|_| _ = b.chat(size, vec![]));
            b.chat(size, vec![egui::Event::PointerMoved(toggle)]);
            assert_eq!(click(&mut b, toggle), ["Voice(CallFriend(2))"]);
            b.state.voice = call(2);
            wait(&mut b, later + 1);
            assert_eq!(click(&mut b, toggle), Vec::<String>::new(), "{later}");
            wait(&mut b, 5);
            assert_eq!(click(&mut b, toggle), ["Voice(SetMuted(true))", "Voice(SetDeaf(true))"], "later it is what is there");
            // On the way out the button for the emoticons comes under the pointer.
            b.chat(size, vec![egui::Event::PointerMoved(door)]);
            assert_eq!(click(&mut b, door), ["Voice(Leave)"]);
            b.state.voice = Default::default();
            wait(&mut b, later + 1);
            assert_eq!(click(&mut b, door), Vec::<String>::new());
            wait(&mut b, 1);
            assert!(!egui::Popup::is_any_open(&b.egui));
        }
    }

    #[test]
    fn a_window_that_came_for_a_call_waits_for_a_click() {
        let mut b = Bench::new();
        let size = vec2(740.0, 600.0);
        b.egui.data_mut(|d| d.insert_temp(untouched(), true));
        b.chat(size, vec![]);
        b.chat(size, vec![egui::Event::Text("for another program".into())]);
        assert_eq!(b.input, "");
        b.click(size, pos2(100.0, 570.0), PointerButton::Primary);
        b.chat(size, vec![egui::Event::Text("hi".into())]);
        assert_eq!(b.input, "hi");
    }

    #[test]
    fn the_tab_of_the_call_is_green_behind_another_one() {
        let mut b = bench::Bench::new(&[friend(2, "Wren", PersonaState::Online, None), friend(3, "Nova", PersonaState::Online, None)]);
        let mut view = State { tabs: vec![Friend(2), Friend(3)], ..Default::default() };
        let bar = Rect::from_min_size(egui::Pos2::ZERO, vec2(700.0, TABS_HIGH));
        let mut green = |b: &mut bench::Bench, front| {
            let (_, rects) = b.run(vec![], |ui, _, cx| tabs(ui, &mut view, cx, &mut Some(front), bar));
            rects.into_iter().filter(|r| r.1 == hex(0x293b28)).map(|r| r.0.left()).collect::<Vec<_>>()
        };
        assert!(green(&mut b, Friend(3)).is_empty());
        b.state.voice = call(2);
        assert_eq!((green(&mut b, Friend(3)), green(&mut b, Friend(2))), (vec![0.0], vec![]));
    }

    #[test]
    fn a_list_offers_the_emoticons_that_one_owns() {
        let mut b = Bench::new();
        b.owns(&["steamhappy", "steamsad"]);
        let size = vec2(740.0, 600.0);
        let key = |key| egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE };
        b.chat(size, vec![]);
        b.chat(size, vec![egui::Event::Text("hi :st".into())]);
        // The first frame in which it is there only measures it.
        b.chat(size, vec![]);
        let texts = b.chat(size, vec![]);
        assert!(texts.iter().any(|t| t.0 == ":steamhappy:") && texts.iter().any(|t| t.0 == ":steamsad:"), "{texts:?}");
        b.chat(size, vec![key(Key::ArrowDown)]);
        b.chat(size, vec![key(Key::Enter)]);
        assert_eq!(b.input, "hi :steamsad: ", "Enter takes the name and does not send yet");
        b.chat(size, vec![key(Key::Enter)]);
        assert_eq!(b.sent.take().last().unwrap(), "SendMessage { to: 2, text: \"hi :steamsad:\" }");
        // Put away, it stays away for this name, and Enter sends.
        b.chat(size, vec![egui::Event::Text(":st".into())]);
        b.chat(size, vec![]);
        b.chat(size, vec![key(Key::Escape)]);
        assert!(!b.chat(size, vec![]).iter().any(|t| t.0 == ":steamhappy:"));
        b.chat(size, vec![key(Key::Enter)]);
        assert_eq!(b.sent.take().last().unwrap(), "SendMessage { to: 2, text: \":st\" }");
    }

    #[test]
    fn shift_and_enter_begin_a_line_under_the_list_too() {
        let mut b = Bench::new();
        b.owns(&["steamhappy", "steamsad"]);
        let size = vec2(740.0, 600.0);
        b.chat(size, vec![]);
        b.chat(size, vec![egui::Event::Text("hi :st".into())]);
        b.chat(size, vec![]);
        b.chat(size, key(Key::Enter, Modifiers::SHIFT));
        assert_eq!(b.input, "hi :st\n");
    }

    #[test]
    fn a_reaction_goes_to_its_message_when_older_ones_come() {
        for how in ["button after the reactions", "menu of the message", "button over the message"] {
            let mut b = Bench::new();
            b.owns(&["steamhappy"]);
            let at = now();
            let luv = model::MessageReaction { reaction_type: 1, reaction: ":luv:".into(), count: 1, reacted: false };
            let said = |n: u64| ChatMessage { reactions: vec![luv.clone()], ..message(2, &format!("word{n}"), at - 100 + n) };
            b.state.chats.insert(2, (4..8).map(said).collect());
            let size = vec2(740.0, 900.0);
            for _ in 0..3 {
                b.chat(size, vec![]);
            }
            let texts = b.chat(size, vec![]);
            let word = place(&texts, "word6");
            match how {
                "button after the reactions" => {
                    let count = texts.iter().filter(|t| t.0 == "1" && t.1.top() > word.bottom()).min_by(|a, b| a.1.top().total_cmp(&b.1.top())).unwrap().1;
                    b.click(size, pos2(count.right() + 3.0 + 5.0 + 11.0, count.center().y), PointerButton::Primary);
                }
                "menu of the message" => {
                    b.click(size, word.center(), PointerButton::Secondary);
                    let react = place(&b.chat(size, vec![]), "React").center();
                    b.click(size, react, PointerButton::Primary);
                }
                _ => {
                    b.chat(size, vec![egui::Event::PointerMoved(word.center())]);
                    let shapes = b.shapes(size, vec![], |ui, t, state, client, input| _ = body(ui, t, state, client, 2, input, size.y, false));
                    b.click(size, button(buttons_in(&shapes).unwrap().1, 0), PointerButton::Primary);
                }
            }
            let open = b.chat(size, vec![]);
            assert!(open.iter().any(|t| t.0 == "EMOTICONS"), "{how}: {open:?}");
            b.state.apply(&client::Event::History { friend: 2, messages: (3..8).map(said).collect() });
            b.sent.take();
            for _ in 0..3 {
                b.chat(size, vec![]);
            }
            let title = place(&b.chat(size, vec![]), "EMOTICONS");
            b.click(size, pos2(title.left() + 14.0, title.center().y + 17.0 + 18.0), PointerButton::Primary);
            assert_eq!(b.sent.take(), [format!("UpdateFriendReaction {{ friend: 2, timestamp: {}, ordinal: 0, reaction_type: 1, reaction: \":steamhappy:\", add: true }}", at - 94)], "{how}");
        }
    }

    #[test]
    fn what_is_typed_under_the_picker_is_a_search() {
        let mut b = Bench::new();
        b.owns(&["steamhappy", "steamsad"]);
        let size = vec2(740.0, 600.0);
        b.chat(size, vec![]);
        // The button is 46 wide, in a hollow of 99 that ends 8 before the one for
        // voice chat, which has 50 and ends 24 before the edge.
        let faces = pos2(size.x - 24.0 - 58.0 - 99.0 + 2.0 + 23.0, size.y - 8.0 - 25.0);
        b.click(size, faces, PointerButton::Primary);
        b.chat(size, vec![egui::Event::Text("sad".into())]);
        place(&b.chat(size, vec![]), "EMOTICONS");
        assert_eq!(b.input, "");
        b.chat(size, key(Key::Enter, Modifiers::NONE));
        b.chat(size, vec![]);
        assert_eq!((b.input.as_str(), b.sent.take().iter().any(|c| c.starts_with("SendMessage"))), (":steamsad:", false));
        // Then the keyboard is in the field again, also when nothing was chosen.
        b.chat(size, vec![egui::Event::Text("!".into())]);
        assert_eq!(b.input, ":steamsad:!");
        b.click(size, faces, PointerButton::Primary);
        for _ in 0..2 {
            b.chat(size, key(Key::Escape, Modifiers::NONE));
        }
        for _ in 0..3 {
            b.chat(size, vec![]);
        }
        assert!(!b.chat(size, vec![]).iter().any(|t| t.0 == "EMOTICONS"));
        b.chat(size, vec![egui::Event::Text("?".into())]);
        assert_eq!(b.input, ":steamsad:!?");
    }

    #[test]
    fn the_first_words_in_a_chat_can_be_an_effect() {
        let flies = |loaded: bool| {
            let mut b = Bench::new();
            let size = vec2(740.0, 600.0);
            if loaded {
                b.state.apply(&client::Event::History { friend: 2, messages: vec![] });
            }
            for _ in 0..3 {
                b.chat(size, vec![]);
            }
            b.state.apply(&client::Event::Message(message(2, r#"[roomeffect type="snow"][/roomeffect]"#, now())));
            let mut counts = Vec::new();
            for _ in 0..40 {
                counts.push(b.shapes(size, vec![], |ui, t, state, client, input| _ = body(ui, t, state, client, 2, input, size.y, false)).len());
            }
            counts[39] > counts[0] + 100
        };
        assert!(flies(true));
        // Before Steam has told what was said, nobody knows that it is new.
        assert!(!flies(false));
    }

    #[test]
    fn the_buttons_of_a_message_lie_over_the_round_one() {
        let mut b = Bench::new();
        let at = now();
        b.state.chats.insert(2, (0..30).map(|n| message(2, &format!("line {n}"), at - 30 + n)).collect());
        let size = vec2(740.0, 300.0);
        let more = Cell::new(false);
        let mut frame = |b: &mut Bench, events| {
            let shapes = b.shapes(size, events, |ui, t, state, client, input| {
                let mut clicked = false;
                with_friend(ui, t, state, client, 2, input, size.y, false, Some(&mut clicked));
                more.set(more.get() || clicked);
            });
            let circle = shapes.iter().enumerate().find_map(|(n, s)| if let egui::Shape::Circle(c) = &s.shape { (c.radius == 16.0).then_some((n, c.center)) } else { None }).unwrap();
            (settings_window::texts(&shapes), buttons_in(&shapes), circle)
        };
        let mut click = |b: &mut Bench, pos| {
            for events in [vec![egui::Event::PointerMoved(pos)], vec![], pressed(pos, PointerButton::Primary, true), pressed(pos, PointerButton::Primary, false), vec![], vec![]] {
                frame(b, events);
            }
            frame(b, vec![])
        };
        click(&mut b, pos2(300.0, 290.0));
        let (texts, _, (_, round)) = click(&mut b, pos2(300.0, 290.0));
        let word = texts.iter().find(|t| t.0.starts_with("line") && t.1.top() > 28.0).unwrap().1;
        let (_, bar, (circle, _)) = click(&mut b, pos2(300.0, word.center().y));
        let (at, bar) = bar.unwrap();
        assert!(at > circle, "painted after it");
        let dots = button(bar, 1);
        assert!(dots.distance(round) < 14.0, "{dots:?} in the circle around {round:?}");
        place(&click(&mut b, dots).0, "Copy");
        assert!(!more.get());
        // Without the bar the round button has its place, although a message is under it.
        click(&mut b, pos2(300.0, 290.0));
        click(&mut b, pos2(300.0, 290.0));
        let (_, bar, _) = click(&mut b, round);
        assert!(more.get() && bar.is_none());
    }

    #[test]
    fn a_message_is_deleted_after_a_question() {
        let mut b = Bench::new();
        let member = |id| model::ChatGroupMember { steam_id: id, account_id: steam_id_to_account(id), rank: 20, state: 2, ..Default::default() };
        b.state.chat_groups.insert(7, ChatGroup { id: 7, rooms: vec![model::ChatRoomChannel { id: 1, ..Default::default() }], default_chat_id: 1, members: vec![member(1), member(2)], full_loaded: true, ..Default::default() });
        let at = now();
        let said = |from, text: &str, ordinal| GroupMessage { group_id: 7, chat_id: 1, from, text: text.into(), time: at, ordinal, ..Default::default() };
        b.state.group_messages.insert((7, 1), vec![said(2, "theirs", 1), said(1, "mine", 2)]);
        let size = vec2(400.0, 400.0);
        let mut ui_state = GroupUiState::default();
        let mut frame = |b: &mut Bench, events| b.shapes(size, events, |ui, t, state, client, _| assert!(group(ui, t, state, client, 7, &mut ui_state, &mut Vec::new(), false, size.y)));
        frame(&mut b, vec![]);
        frame(&mut b, vec![]);
        for (text, wide) in [("theirs", 52.0), ("mine", 76.0)] {
            let word = place(&settings_window::texts(&frame(&mut b, vec![])), text);
            frame(&mut b, vec![egui::Event::PointerMoved(word.center())]);
            let bar = buttons_in(&frame(&mut b, vec![])).unwrap().1;
            assert_eq!(bar.width(), wide, "only one's own message can be deleted");
            if text == "mine" {
                let pos = button(bar, 1);
                for events in [vec![egui::Event::PointerMoved(pos)], vec![], pressed(pos, PointerButton::Primary, true), pressed(pos, PointerButton::Primary, false), vec![]] {
                    frame(&mut b, events);
                }
            }
        }
        assert!(!b.sent.take().iter().any(|c| c.starts_with("Delete")), "nothing goes before the answer");
        assert!(matches!(&ui_state.modal, Some(GroupModal::ConfirmDelete { group_id: 7, chat_id: 1, message, name }) if *message == (at as u32, 2) && name == "Me"));
    }

    #[test]
    fn all_that_a_message_can_say_is_drawn() {
        let mut b = Bench::new();
        let at = now();
        let raws = [
            "/me waves", "well [emoticon]nosuchface[/emoticon]", "[spoiler]he dies[/spoiler]", "[quote]said[/quote]", "[code]let x;[/code]", r#"[random min="1" max="100" result="7"][/random]"#,
            r#"[flip result="heads"][/flip]"#, r#"[sticker type="Dog"][/sticker]"#, r#"[roomeffect type="snow"][/roomeffect]"#, r#"[roomeffect type="later"][/roomeffect]"#,
        ];
        let mut said: Vec<_> = raws.into_iter().enumerate().map(|(n, raw)| ChatMessage::new(2, 2, raw, (at - 100, n as u32))).collect();
        said[1].reactions.push(model::MessageReaction { reaction_type: 1, reaction: ":luv:".into(), count: 2, reacted: true });
        b.state.chats.insert(2, said);
        let size = vec2(740.0, 1400.0);
        b.chat(size, vec![]);
        let texts = b.chat(size, vec![]);
        let place = |text: &str| texts.iter().find(|t| t.0 == text).unwrap_or_else(|| panic!("no {text} in {texts:?}")).1;
        for text in ["waves", "well :nosuchface:", "said", "let x;", "/random 1-100 : ", "/flip:", "HEADS", "Wren made it snow!", "Replay effect", "2"] {
            place(text);
        }
        assert_eq!(texts.iter().filter(|t| t.0 == "Wren").count(), 2, "in front of what he does, and over what he says");
        // The effect that this version does not know leaves no row behind.
        assert!(!texts.iter().any(|t| t.0.contains("later")));
        // My reaction is taken back with a click.
        let pos = place("2").center();
        let button = |pressed| egui::Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
        for events in [vec![egui::Event::PointerMoved(pos)], vec![button(true)], vec![button(false)]] {
            b.chat(size, events);
        }
        assert_eq!(b.sent.take(), [format!("UpdateFriendReaction {{ friend: 2, timestamp: {}, ordinal: 1, reaction_type: 1, reaction: \":luv:\", add: false }}", at - 100)]);
    }

    #[test]
    fn a_group_has_its_channels_and_members_where_there_is_room() {
        let mut b = Bench::new();
        let room = |id, name: &str| model::ChatRoomChannel { id, name: name.into(), ..Default::default() };
        let member = |id| model::ChatGroupMember { steam_id: id, account_id: steam_id_to_account(id), rank: 20, state: 2, ..Default::default() };
        b.state.chat_groups.insert(7, ChatGroup { id: 7, name: "Squad".into(), rooms: vec![room(1, "General"), room(2, "")], default_chat_id: 1, members: vec![member(1), member(2)], full_loaded: true, ..Default::default() });
        b.state.group_messages.insert((7, 1), vec![GroupMessage {
            group_id: 7, chat_id: 1, from: 2, text: "hi all".into(), time: now(), ordinal: 1, invite: None, group_invite: None, deleted: false, server_msg: None, reactions: vec![], mentioned_me: false, media: vec![], ..Default::default()
        }]);
        let mut ui_state = GroupUiState::default();
        let mut seen = |b: &mut Bench, wide: f32| {
            let mut texts = Vec::new();
            for _ in 0..2 {
                texts = b.run(vec2(wide, 600.0), vec![], |ui, t, state, client, _| assert!(group(ui, t, state, client, 7, &mut ui_state, &mut Vec::new(), false, 600.0)));
            }
            texts.into_iter().map(|t| t.0).collect::<Vec<_>>()
        };
        let wide = seen(&mut b, 1000.0);
        for text in ["Text Channel", "General", "Home channel", "hi all", "Group members"] {
            assert!(wide.iter().any(|t| t == text), "no {text} in {wide:?}");
        }
        assert_eq!(b.sent.take(), ["OpenChatGroup { group_id: 7 }", "LoadGroupHistory { group_id: 7, chat_id: 1, before: None }"].map(|s| s.to_owned()).to_vec());
        let narrow = seen(&mut b, 420.0);
        assert!(narrow.iter().any(|t| t == "General") && !narrow.iter().any(|t| t == "Text Channel" || t == "Group members"), "{narrow:?}");
    }

    #[test]
    fn a_member_gets_roles_in_their_menu() {
        let mut b = Bench::new();
        let role = |role_id, name: &str, ordinal| model::ChatRole { role_id, name: name.into(), ordinal };
        let member = |id, role_ids: &[u64]| model::ChatGroupMember { steam_id: id, account_id: steam_id_to_account(id), role_ids: role_ids.into(), ..Default::default() };
        let rights = |role_id, can_kick| model::ChatRoleActions { role_id, can_kick, can_change_user_roles: can_kick, ..Default::default() };
        let g = ChatGroup {
            id: 7, name: "Squad".into(), owner_id: model::account_to_steam_id(1), default_role_id: 9, full_loaded: true,
            roles: vec![role(3, "Captains", 0), role(4, "Referees", 1), role(9, "#ChatRoomRole_Member", 2)],
            role_actions: vec![rights(3, true), rights(4, false), rights(9, false)],
            members: vec![member(1, &[9]), member(2, &[4, 9])],
            ..Default::default()
        };
        b.state.chat_groups.insert(7, g);
        let mut ui_state = GroupUiState::default();
        let size = vec2(1000.0, 600.0);
        let mut frame = |b: &mut Bench, events| b.run(size, events, |ui, t, state, client, _| assert!(group(ui, t, state, client, 7, &mut ui_state, &mut Vec::new(), false, 600.0)));
        let find = |texts: &[(String, Rect)], text: &str| texts.iter().rev().find(|t| t.0 == text).unwrap_or_else(|| panic!("no {text:?} in {texts:?}")).1.center();
        let mut open = |b: &mut Bench, name: &str, entry: &str| {
            let texts = frame(b, vec![]);
            let at = find(&texts, name);
            for events in [vec![egui::Event::PointerMoved(at)], pressed(at, PointerButton::Secondary, true), pressed(at, PointerButton::Secondary, false), vec![]] {
                frame(b, events);
            }
            let texts = frame(b, vec![]);
            // The entries stand beside the menu, or under theirs where there is no room.
            let at = find(&texts, entry);
            for events in [vec![egui::Event::PointerMoved(at)], pressed(at, PointerButton::Primary, true), pressed(at, PointerButton::Primary, false), vec![], vec![]] {
                frame(b, events);
            }
            frame(b, vec![])
        };
        let texts = open(&mut b, "Wren", "Edit Roles");
        assert!(texts.iter().any(|t| t.0 == "Everyone") && texts.iter().any(|t| t.0 == "Kick"), "{texts:?}");
        b.sent.take();
        for (name, change) in [("Captains", "GiveRole { steam_id: 2, role: 3 }"), ("Referees", "TakeRole { steam_id: 2, role: 4 }")] {
            let texts = frame(&mut b, vec![]);
            let at = find(&texts, name);
            for events in [vec![egui::Event::PointerMoved(at)], pressed(at, PointerButton::Primary, true), pressed(at, PointerButton::Primary, false)] {
                frame(&mut b, events);
            }
            assert_eq!(b.sent.take(), [format!("ChangeGroup {{ group_id: 7, change: {change} }}")], "the menu stays open");
        }
        // Everybody keeps the default role.
        let texts = frame(&mut b, vec![]);
        let at = find(&texts, "Everyone");
        for events in [vec![egui::Event::PointerMoved(at)], pressed(at, PointerButton::Primary, true), pressed(at, PointerButton::Primary, false)] {
            frame(&mut b, events);
        }
        assert!(b.sent.take().is_empty());

        // Who can give no role sees only those that somebody has, and does not kick.
        let mut b2 = Bench::new();
        let mut g = b.state.chat_groups[&7].clone();
        g.owner_id = 5;
        b2.state.chat_groups.insert(7, g);
        let texts = frame(&mut b2, vec![]);
        let at = find(&texts, "Wren");
        for events in [vec![egui::Event::PointerMoved(at)], pressed(at, PointerButton::Secondary, true), pressed(at, PointerButton::Secondary, false), vec![]] {
            frame(&mut b2, events);
        }
        let texts = frame(&mut b2, vec![]);
        assert!(texts.iter().any(|t| t.0 == "View Roles") && !texts.iter().any(|t| t.0 == "Kick" || t.0 == "Edit Roles"), "{texts:?}");
    }

    #[test]
    fn an_account_takes_its_chats_with_it() {
        let mut state = State { tabs: vec![Friend(2), Group(7)], seen: true, read: true, ..Default::default() };
        state.drafts.insert(2, "secret".into());
        state.allowed.insert(9);
        let group = state.groups.entry(7).or_default();
        group.loaded_groups.insert(7);
        group.loaded_channels.insert((7, 1), std::time::Instant::now());
        // The connection came back: what was said meanwhile is asked for.
        let sent = Default::default();
        state.load_again(&Into(&sent));
        assert_eq!(sent.take(), ["LoadHistory { friend: 2 }"]);
        assert!(state.groups[&7].loaded_groups.is_empty() && state.groups[&7].loaded_channels.is_empty());
        assert_eq!((state.tabs.len(), &state.drafts[&2][..]), (2, "secret"));
        state.forget_account();
        assert!(state.tabs.is_empty() && state.drafts.is_empty() && state.groups.is_empty() && state.allowed.is_empty() && !state.read);
        assert!(state.seen, "the window is still to be closed");
    }

    #[test]
    fn a_window_that_lost_the_keyboard_reads_nothing_before_its_next_frame() {
        let state = State { read: true, ..Default::default() };
        let reads = |focused: Option<bool>| {
            let ctx = egui::Context::default();
            let mut raw = egui::RawInput::default();
            raw.viewports.insert(window_id(), egui::ViewportInfo { focused, ..Default::default() });
            let mut out = ctx.run_ui(raw, |_| {});
            out.textures_delta.clear();
            (state.reads(&ctx), State::default().reads(&ctx))
        };
        assert_eq!([Some(true), None, Some(false)].map(reads), [(true, false), (true, false), (false, false)]);
    }

    #[test]
    fn a_tab_lights_up_for_what_is_not_on_screen() {
        let mut client = Client { steam_id: 1, ..Default::default() };
        client.unread.insert(2, 1);
        let room = |id, unread| model::ChatRoomChannel { id, unread, ..Default::default() };
        client.chat_groups.insert(7, ChatGroup { id: 7, name: "Squad".into(), rooms: vec![room(1, 1), room(2, 0)], ..Default::default() });
        let mut state = State { read: true, ..Default::default() };
        state.groups.entry(7).or_default().chat_id = Some(1);
        let lit = |state: &State, client: &Client| [Friend(2), Group(7)].map(|t| [true, false].map(|front| state.unread(client, t, front)));
        assert_eq!(lit(&state, &client), [[false, true], [false, true]]);
        // Another channel of the group in front.
        client.chat_groups.get_mut(&7).unwrap().rooms[1].unread = 1;
        assert_eq!(lit(&state, &client)[1], [true, true]);
        // The window has lost the keyboard.
        state.read = false;
        assert_eq!(lit(&state, &client), [[true, true], [true, true]]);
        assert!(!state.unread(&client, Friend(3), true));
    }

    #[test]
    fn an_open_window_is_found_by_the_title_it_has() {
        let mut state = State { asked: true, ..Default::default() };
        assert_eq!(state.raise("Wren"), None, "it opens");
        state.seen = true;
        assert_eq!(state.raise("Wren"), None, "nobody asked");
        state.asked = true;
        assert_eq!(state.raise("Nova").as_deref(), Some("Wren"));
        state.asked = true;
        assert_eq!(state.raise("Nova").as_deref(), Some("Nova"));
    }

    #[test]
    fn strangers_get_a_warning_until_the_player_chooses() {
        let mut state = State::default();
        let mut client = Client { steam_id: 1, ..Default::default() };
        assert!(!state.warns(&client, 9), "nobody knows yet who is a friend");
        client.apply(&client::Event::Friends(vec![(2, Relationship::Friend), (3, Relationship::Blocked), (4, Relationship::RequestRecipient)]));
        assert_eq!([1, 2, 3, 4, 9].map(|id| state.warns(&client, id)), [false, false, false, true, true]);
        state.allowed.insert(9);
        assert!(!state.warns(&client, 9));

        let mut b = Bench::new();
        let mut run = |events| {
            let mut picked = None;
            let texts = b.run(vec2(740.0, 600.0), events, |ui, _, _, _, _| picked = stranger(ui));
            (texts, picked)
        };
        run(vec![]);
        let (texts, _) = run(vec![]);
        for (label, answer) in [("Block Communications", false), ("Allow Communications", true)] {
            let at = texts.iter().find(|t| t.0 == label).unwrap().1.center();
            let button = |pressed| egui::Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
            run(vec![egui::Event::PointerMoved(at)]);
            run(vec![button(true)]);
            assert_eq!(run(vec![button(false)]).1, Some(answer));
        }
        // In the narrowest window the buttons stand under the words, and there is
        // room for the field and two messages.
        for (size, under) in [(vec2(740.0, 600.0), false), (vec2(400.0, 351.0), true)] {
            let mut high = 0.0;
            let texts = b.run(size, vec![], |ui, _, _, _, _| {
                let top = ui.cursor().top();
                stranger(ui);
                high = ui.cursor().top() - top;
            });
            let place = |start: &str| texts.iter().find(|t| t.0.starts_with(start)).unwrap().1;
            assert_eq!(place("Block").top() > place("NOTE").top() + 60.0, under, "{texts:?}");
            assert!(place("Allow").right() < size.x && size.y - high >= 140.0, "{high} of {}", size.y);
        }
    }

    #[test]
    fn a_chat_is_read_only_at_its_end() {
        let mut b = Bench::new();
        let at = now();
        b.state.chats.insert(2, (0..60).map(|i| message(2, &format!("line {i}"), at - 60 + i)).collect());
        let end = std::cell::Cell::new(false);
        let mut frame = |b: &mut Bench, events| b.run(vec2(740.0, 400.0), events, |ui, t, state, client, input| end.set(with_friend(ui, t, state, client, 2, input, 400.0, false, None).end));
        frame(&mut b, vec![]);
        frame(&mut b, vec![]);
        assert!(end.get());
        // A new message at the end is seen at once.
        b.state.chats.get_mut(&2).unwrap().push(message(2, "one more", at));
        frame(&mut b, vec![]);
        assert!(end.get());
        let wheel = |y| egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: vec2(0.0, y), phase: egui::TouchPhase::Move, source: egui::MouseWheelSource::Trackpad, modifiers: Modifiers::NONE };
        frame(&mut b, vec![egui::Event::PointerMoved(pos2(300.0, 150.0))]);
        frame(&mut b, vec![wheel(200.0)]);
        for _ in 0..20 {
            frame(&mut b, vec![]);
        }
        assert!(!end.get());
        b.state.chats.get_mut(&2).unwrap().push(message(2, "unseen", at));
        frame(&mut b, vec![]);
        assert!(!end.get());
    }

    #[test]
    fn each_channel_keeps_its_own_draft() {
        let mut b = Bench::new();
        let room = |id, name: &str| model::ChatRoomChannel { id, name: name.into(), ..Default::default() };
        b.state.chat_groups.insert(7, ChatGroup { id: 7, name: "Squad".into(), rooms: vec![room(1, "General"), room(2, "Raids")], default_chat_id: 1, my_rank: 50, ..Default::default() });
        let mut ui_state = GroupUiState::default();
        let mut type_in = |channel, text: &str| {
            ui_state.chat_id = Some(channel);
            for events in [vec![], vec![], vec![egui::Event::Text(text.into())]] {
                b.run(vec2(1000.0, 600.0), events, |ui, t, state, client, _| assert!(group(ui, t, state, client, 7, &mut ui_state, &mut Vec::new(), false, 600.0)));
                // The field of the other channel is another one.
                b.egui.data_mut(|d| d.insert_temp(wants_field(), true));
            }
            [1, 2].map(|c| ui_state.drafts.get(&(7, c)).cloned().unwrap_or_default())
        };
        assert_eq!(type_in(1, "one"), ["one", ""]);
        assert_eq!(type_in(2, "two"), ["one", "two"]);
        assert_eq!(type_in(1, "!"), ["one!", "two"]);
    }

    #[test]
    fn keys_go_through_the_tabs() {
        let mut b = Bench::new();
        let (mut tabs, mut front) = (vec![Friend(1), Group(7), Friend(2)], Some(Friend(2)));
        let mut press = |key, modifiers| {
            let key = egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers };
            b.run(vec2(740.0, 600.0), vec![key], |ui, _, _, _, _| keys(ui, &mut tabs, &mut front));
            (tabs.len(), front)
        };
        let ctrl = Modifiers { ctrl: true, command: true, ..Modifiers::NONE };
        assert_eq!(press(Key::Tab, ctrl), (3, Some(Friend(1))), "after the last one comes the first");
        assert_eq!(press(Key::Tab, ctrl | Modifiers::SHIFT), (3, Some(Friend(2))));
        assert_eq!(press(Key::PageUp, ctrl), (3, Some(Group(7))));
        assert_eq!(press(Key::PageDown, ctrl), (3, Some(Friend(2))));
        assert_eq!(press(Key::Tab, Modifiers::NONE), (3, Some(Friend(2))));
        assert_eq!(press(Key::W, ctrl), (2, Some(Group(7))));
        press(Key::W, ctrl);
        assert_eq!(press(Key::W, ctrl), (0, None));
        assert_eq!(press(Key::W, ctrl), (0, None));
    }


    fn bar(b: &mut bench::Bench, state: &mut State, front: &mut Option<ChatTarget>, events: Vec<egui::Event>) -> Vec<(String, Rect)> {
        b.run(events, |ui, _, cx| {
            let bar = ui.max_rect().with_max_y(TABS_HIGH);
            tabs(ui, state, cx, front, bar);
        }).0
    }

    #[test]
    fn the_tab_in_front_is_in_sight() {
        let people: Vec<Persona> = (0..6).map(|i| friend(10 + i, &format!("Friend{i}"), PersonaState::Online, None)).collect();
        let mut b = bench::Bench::new(&people);
        b.size = vec2(740.0, 650.0);
        let (mut state, mut front) = (State { tabs: vec![Friend(10)], ..Default::default() }, Some(Friend(10)));
        let mut seen = |b: &mut bench::Bench, state: &mut State, front: &mut Option<ChatTarget>, name: &str| {
            let mut texts = Vec::new();
            for _ in 0..20 {
                texts = bar(b, state, front, vec![]);
            }
            let x = place(&texts, name).x_range();
            // The strip ends at 597 once the tabs do not fit.
            assert!(x.min >= 0.0 && x.max <= 597.0, "{name} from {} to {}", x.min, x.max);
        };
        for more in 1..6u64 {
            state.tabs.push(Friend(10 + more));
            front = Some(Friend(10 + more));
            seen(&mut b, &mut state, &mut front, &format!("Friend{more}"));
        }
        front = Some(Friend(10));
        seen(&mut b, &mut state, &mut front, "Friend0");
        // The window became narrower.
        front = Some(Friend(12));
        seen(&mut b, &mut state, &mut front, "Friend2");
        b.size.x = 400.0;
        for _ in 0..20 {
            bar(&mut b, &mut state, &mut front, vec![]);
        }
        assert!(place(&bar(&mut b, &mut state, &mut front, vec![]), "Friend2").right() <= 257.0);
    }

    #[test]
    fn a_tab_names_the_friend_and_the_game_and_asks_in_its_own_window() {
        let mut nova = friend(2, "Nova", PersonaState::Online, Some(570));
        nova.nickname = Some("Chess club".into());
        let mut b = bench::Bench::new(&[nova]);
        b.size = vec2(740.0, 650.0);
        b.state.chat_groups.insert(7, ChatGroup { id: 7, name: "Squad".into(), ..Default::default() });
        let (mut state, mut front) = (State { tabs: vec![Friend(2), Group(7)], ..Default::default() }, Some(Friend(2)));
        bar(&mut b, &mut state, &mut front, vec![]);
        let texts = bar(&mut b, &mut state, &mut front, vec![]);
        // The rest of the nickname is cut; the text of a line is whole all the same.
        assert!(place(&texts, "Nova (Chess club)").center().y < place(&texts, "Dota 2").center().y);
        let mut click = |at: egui::Pos2, button| {
            bar(&mut b, &mut state, &mut front, vec![egui::Event::PointerMoved(at)]);
            for pressed in [true, false] {
                bar(&mut b, &mut state, &mut front, vec![egui::Event::PointerButton { pos: at, button, pressed, modifiers: Modifiers::NONE }]);
            }
            bar(&mut b, &mut state, &mut front, vec![])
        };
        let texts = click(place(&texts, "Squad").center(), PointerButton::Secondary);
        click(place(&texts, "Leave Group Chat").center(), PointerButton::Primary);
        assert!(b.asked.is_empty());
        assert_eq!(front, Some(Group(7)));
        assert!(matches!(&state.groups[&7].modal, Some(GroupModal::ConfirmLeave { group_id: 7, name }) if name == "Squad"));
    }
}
