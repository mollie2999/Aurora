//! The friends list in a window of its own: one's own state, the search, the
//! groups of friends, the requests and the group chats. The menus are in
//! `friends_menu.rs`, the card of a friend in `friends_card.rs`, the questions
//! about friends in `friends_dialogs.rs`.
//! Places and colors were read off pictures of the Steam client at scale 1.

use super::friends_dialogs::Dialog;
use super::{chat, friends_card as card, friends_dialogs as dialogs, friends_menu as menu, glyphs, settings_window, voice};
use crate::app::SteamApp;
use crate::builtin::group_chat::{self, ChatTarget, GroupModal, GroupUiState};
use crate::builtin::hub::group as groups;
use client::community_actions::ClanRelationship;
use client::{Client, Command, Link, State as Steam};
use egui::{Align, Color32, CornerRadius, Painter, Pos2, Rect, Response, Role, ScrollArea, Sense, Ui, UiBuilder, Vec2, ViewportId, WidgetInfo, pos2, vec2};
use extensions::{Action, Registry};
use i18n::t;
use local::LocalState;
use model::{AppId, ChatGroup, GroupChatId, Persona, PersonaState, Relationship, SteamId, art};
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use ui::Theme;
use ui::steam_style::{self as s, hex};
use ui::widgets as w;

/// Size of the window at first, and the smallest one.
const FIRST_SIZE: [f32; 2] = [300.0, 650.0];
const LEAST_SIZE: [f32; 2] = [226.0, 400.0];

const SQUARE: CornerRadius = CornerRadius::ZERO;
/// Fill of the header and of the row of tabs in the chat.
pub(super) const HEADER: Color32 = hex(0x1c232c);
/// The two bars with a title.
const BAR: Color32 = hex(0x434953);
/// Titles and glyphs of the bars.
const PALE: Color32 = hex(0xb7ccd5);
/// Titles of groups and names of group chats.
pub(super) const GROUP: Color32 = hex(0xc5d6d4);
/// Counts and nicknames.
pub(super) const GREY: Color32 = hex(0x676666);
/// Requests, and the title of the window while signed out.
const AMBER: Color32 = hex(0xffc628);

const HEADER_HIGH: f32 = 75.0;
const BAR_HIGH: f32 = 30.0;
const FOOT_HIGH: f32 = 26.0;
/// From one row to the next. 42 of it light up under the pointer.
const ROW: f32 = 44.0;
/// From one group chat to the next.
const CHAT_ROW: f32 = 50.0;
/// The row with the faces of friends in its voice channels.
const FACES: f32 = 18.0;
/// The space over the unfolded voice channels of a group, and under them with the line there.
const BAND: [f32; 2] = [4.0, 5.0];

/// What the window keeps across restarts.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Saved {
    /// Sizes of this window and of the one with the chats.
    pub list: [f32; 2],
    pub chat: [f32; 2],
    /// The groups that are folded, by their keys.
    pub folded: BTreeSet<String>,
    /// How much of the window the group chats may take, and whether they are folded.
    pub chats_high: f32,
    pub chats_folded: bool,
    /// Offline friends in the order they were last seen.
    pub offline_by_time: bool,
    /// Group chats among the favorites. The friends are in `Prefs::favorite_friends`.
    pub favorite_chats: Vec<GroupChatId>,
    /// The note about the favorites was put away.
    pub hint_read: bool,
    /// Messages and friends do not pop up.
    pub do_not_disturb: bool,
    /// The note that a call goes on without its chat was put away.
    pub voice_goes_on: bool,
}

impl Default for Saved {
    fn default() -> Self {
        Self {
            list: FIRST_SIZE,
            chat: chat::FIRST_SIZE,
            folded: BTreeSet::from(["offline".into()]),
            chats_high: 224.0,
            chats_folded: false,
            offline_by_time: false,
            favorite_chats: Vec::new(),
            hint_read: false,
            do_not_disturb: false,
            voice_goes_on: false,
        }
    }
}

/// What this view remembers between frames.
#[derive(Default)]
pub struct State {
    /// The window was asked for: it comes to the front, also when it is open.
    asked: bool,
    /// It is on screen.
    seen: bool,
    /// What is written in the field for a name, while that is open.
    search: Option<String>,
    /// The requests are shown in place of the friends.
    requests: bool,
    answers: Answers,
    card: card::State,
    /// The group chats that show all their voice channels.
    pub(super) unfolded: BTreeSet<GroupChatId>,
    /// The friend whose menu is open.
    pub(super) menu: Option<menu::OfFriend>,
    pub(super) dialog: Option<(ViewportId, Dialog)>,
}

impl State {
    /// Drops the search, the answers and the question that were about the
    /// friends of an account that is no longer signed in.
    pub fn forget_account(&mut self) {
        *self = Self { asked: self.asked, seen: self.seen, ..Default::default() };
    }
}

/// What was chosen for the requests before "Confirm".
#[derive(Default)]
struct Answers {
    accept: BTreeMap<SteamId, bool>,
    block: BTreeSet<SteamId>,
}

/// What the parts of the window read, and where they put what they ask for.
pub(super) struct Cx<'a> {
    pub state: &'a Steam,
    pub local: &'a LocalState,
    pub client: &'a Client,
    pub theme: &'a Theme,
    pub zoom: f32,
    pub saved: &'a mut Saved,
    pub favorites: &'a mut Vec<SteamId>,
    pub registry: &'a mut Registry,
    pub groups: &'a mut GroupUiState,
    pub asked: Vec<Ask>,
    pub actions: &'a mut Vec<Action>,
}

/// What needs the whole app, after the window is drawn.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Ask {
    Chat(ChatTarget),
    Dialog(Dialog),
    Launch(AppId),
}

impl Cx<'_> {
    pub fn go(&mut self, page: &str, arg: String) {
        self.actions.push(Action::Navigate { page: page.into(), arg: Some(arg) });
    }
}

pub fn window_id() -> ViewportId {
    // The name of Aurora's own window: the client wakes that one for news.
    ViewportId::from_hash_of("friends-window")
}

/// Opens the window, or brings it to the front.
pub fn open(app: &mut SteamApp) {
    if !crate::parental::may(app, Some(model::parental::Feature::Friends), None) {
        return;
    }
    app.friends_window.open = true;
    app.steam.friends.asked = true;
}

/// [`open`] for a page, which doesn't have the app at hand: it is done in the next frame.
pub fn open_later(ctx: &egui::Context) {
    ctx.data_mut(|d| d.insert_temp(egui::Id::unique("steam-open-friends"), true));
    ctx.request_repaint();
}

pub fn open_asked(app: &mut SteamApp, ctx: &egui::Context) {
    if ctx.data_mut(|d| d.remove_temp::<bool>(egui::Id::unique("steam-open-friends"))).is_some() {
        open(app);
    }
}

/// The questions that another part of Aurora asks about a friend, in place of
/// `shell::friend_dialogs`.
pub fn questions(app: &mut SteamApp, ctx: &egui::Context) -> bool {
    use crate::shell::FriendDialog as Old;
    if let Some((window, old)) = app.friend_dialog.take() {
        let dialog = match old {
            Old::Nickname { id, text } => Dialog::Nickname { id, text },
            Old::Server { name, game, addr } => Dialog::Server { name, game, addr },
            Old::Remove { id, .. } => Dialog::Remove(id),
            Old::Block { id, .. } => Dialog::Block { id, block: true },
        };
        app.steam.friends.dialog = Some((window, dialog));
    }
    dialogs::show(app, ctx);
    true
}

/// The window with the list and the one with the chats, in place of
/// `friends_window::show`.
pub fn show(app: &mut SteamApp, ctx: &egui::Context, actions: &mut Vec<Action>) -> bool {
    // Big Picture has a list of its own and covers the screen.
    if app.bigpicture.active {
        return true;
    }
    chat::show(app, ctx, actions);
    if !app.friends_window.open {
        if std::mem::take(&mut app.steam.friends.seen) {
            settings_window::closed(ctx, window_id());
        }
        return true;
    }
    let title = t!("Friends List|steam");
    if std::mem::take(&mut app.steam.friends.asked) && app.steam.friends.seen && settings_window::raise(ctx, app.tray.wayland(), window_id(), title) {
        return true;
    }
    app.steam.friends.seen = true;
    let builder = settings_window::builder(ctx, window_id(), title, app.prefs.steam_friends.list, LEAST_SIZE);
    crate::friends_window::window(app, ctx, window_id(), builder, actions, draw);
    true
}

fn draw(app: &mut SteamApp, ui: &mut Ui, actions: &mut Vec<Action>) {
    let ctx = ui.ctx().clone();
    let mut view = std::mem::take(&mut app.steam.friends);
    let mut asked = Vec::new();
    let open = settings_window::framed(ui, window_id(), LEAST_SIZE, 0.58, |ui| {
        app.prefs.steam_friends.list = ui.max_rect().size().into();
        crate::chrome::drag_area(ui, ui.max_rect().with_max_y(HEADER_HIGH), true);
        with_cx(app, actions, &mut asked, |cx| contents(ui, &mut view, cx));
    });
    app.friends_window.open = open;
    app.steam.friends = view;
    finish(app, &ctx, asked, actions);
    dialogs::show(app, &ctx);
    voice::questions(app, &ctx);
    super::group_settings::take(&mut app.steam.group_settings, &ctx, &mut app.friends_window.group_ui);
    group_chat::modals(&ctx, &app.prefs.theme.clone(), &app.state, &app.client, &mut app.friends_window.group_ui);
}

/// Runs `add` with what the parts of these windows need of the app.
pub(super) fn with_cx<R>(app: &mut SteamApp, actions: &mut Vec<Action>, asked: &mut Vec<Ask>, add: impl FnOnce(&mut Cx) -> R) -> R {
    let mut cx = Cx {
        state: &app.state,
        local: &app.local,
        client: &app.client,
        theme: &app.prefs.theme,
        zoom: app.prefs.zoom,
        saved: &mut app.prefs.steam_friends,
        favorites: &mut app.prefs.favorite_friends,
        registry: &mut app.registry,
        groups: &mut app.friends_window.group_ui,
        asked: Vec::new(),
        actions,
    };
    let out = add(&mut cx);
    asked.append(&mut cx.asked);
    out
}

/// Does what the windows asked for.
pub(super) fn finish(app: &mut SteamApp, ctx: &egui::Context, asked: Vec<Ask>, actions: &mut Vec<Action>) {
    for ask in asked {
        match ask {
            Ask::Chat(target) => {
                chat::open(app, ctx, target);
            }
            Ask::Dialog(dialog) => app.steam.friends.dialog = Some((ctx.viewport_id(), dialog)),
            Ask::Launch(id) => {
                app.route_link(ctx, &format!("steam://run/{id}"), actions);
            }
        }
    }
    // A page opens in the main window, which may be behind this one or in the tray.
    if actions.iter().any(|a| matches!(a, Action::Navigate { page, .. } if page != "settings")) {
        app.steam.settings.to_main = true;
        ctx.request_repaint_of(ViewportId::ROOT);
    }
}

// ---------- the window ----------

fn contents(ui: &mut Ui, view: &mut State, cx: &mut Cx) {
    let all = ui.max_rect();
    let me = cx.state.me().cloned().unwrap_or_default();
    // Signed out by the player, or without a connection.
    let off = cx.state.link != Link::Online || cx.state.me().is_some_and(|p| p.state == PersonaState::Offline);
    let foot = all.with_min_y(all.bottom() - FOOT_HIGH);
    header(ui, cx, &me, all.with_max_y(all.top() + HEADER_HIGH + if off { 9.0 } else { 0.0 }));
    if off {
        signed_out(ui, cx, Rect::from_min_max(pos2(all.left(), all.top() + HEADER_HIGH + 9.0), foot.right_top()));
    } else {
        typed(ui, view);
        let call = voice::in_list(ui, cx.state).round();
        let top = all.top() + HEADER_HIGH + call;
        if call > 0.0 {
            voice::list_bar(ui, cx, Rect::from_min_max(pos2(all.left(), all.top() + HEADER_HIGH), pos2(all.right(), top)));
        }
        let bar = Rect::from_min_size(pos2(all.left(), top), vec2(all.width(), BAR_HIGH));
        friends_bar(ui, view, cx, bar);
        let rest = Rect::from_min_max(bar.left_bottom(), foot.right_top());
        // The group chats take what they need, as long as some friends stay in sight.
        let chats = cx.state.chat_groups.len();
        let voices = cx.state.chat_groups.values().map(|g| voices_high(cx.state, g, view.unfolded.contains(&g.id))).sum::<f32>();
        let needed = if chats == 0 { 72.0 } else { CHAT_ROW * chats as f32 + 2.0 + voices };
        let most = (rest.height() - BAR_HIGH - 32.0).max(0.0);
        let high = if cx.saved.chats_folded { 0.0 } else { needed.min(cx.saved.chats_high).min(most) };
        let split = foot.top() - high - BAR_HIGH;
        let list = rest.with_max_y(split);
        if view.requests {
            requests(ui, view, cx, list);
        } else {
            friends(ui, view, cx, list);
        }
        group_chats(ui, view, cx, Rect::from_min_max(pos2(all.left(), split), foot.right_top()), needed.min(most));
        menu::show(ui, &mut view.menu, cx);
        card::show(ui, &mut view.card, cx);
        voice::settle(ui, cx.state, all);
    }
    ui.painter().rect_filled(foot, SQUARE, hex(0x22252b));
    ui.painter().rect_filled(foot.with_max_y(foot.top() + 1.0), SQUARE, hex(0x2a2f36));
}

/// A letter that is typed over the list begins a search with it.
fn typed(ui: &Ui, view: &mut State) {
    let busy = view.requests || ui.memory(|m| m.top_modal_layer().is_some()) || egui::Popup::is_any_open(ui.ctx());
    let id = field_id(ui);
    if busy || ui.memory(|m| m.has_focus(id)) {
        return;
    }
    // The space bar is the click of the row with the keyboard.
    let letter = ui.input(|i| (!i.modifiers.any() || i.modifiers.shift_only()) && i.events.iter().any(|e| matches!(e, egui::Event::Text(t) if !t.trim().is_empty())));
    if letter {
        // The field is drawn after this and takes the letter itself.
        view.search.get_or_insert_default();
        ui.memory_mut(|m| m.request_focus(id));
    }
}

/// The field with the name that is searched for.
fn field_id(ui: &Ui) -> egui::Id {
    ui.scope_id().with("friend-name")
}

/// The light of one's own state behind the picture, at `p` of the header.
fn glow(p: Pos2, header: Rect, light: Color32) -> Color32 {
    let from = p - pos2(header.left() + 15.0, header.top() + 26.0);
    let far = vec2(from.x / 190.0, from.y / 102.0).length();
    w::mix(HEADER, light, (1.0 - far).max(0.0).powf(1.13))
}

fn header(ui: &mut Ui, cx: &mut Cx, me: &Persona, rect: Rect) {
    let light = match tone(me).bar {
        Some(ONLINE) => hex(0x284455),
        Some(_) => hex(0x33422f),
        None => HEADER,
    };
    let p = ui.painter();
    p.add(s::shaded(rect, 24, 12, 0.0, |at| glow(at, rect, light)));
    // The light of the top edge of the window falls on it.
    let blue = |x: u32| hex(x).gamma_multiply(0.12);
    for (from, to, x) in [(0x00b5e4, 0x175be4, 0.0), (0x175be4, 0x2d5be4, 0.5)] {
        let half = Rect::from_min_size(rect.min + vec2(rect.width() * x, 0.0), vec2(rect.width() / 2.0, 24.0));
        p.add(s::shaded(half, 4, 6, 0.0, |at| w::mix(blue(from), blue(to), (at.x - half.left()) / half.width()).gamma_multiply(1.0 - (at.y - half.top()) / half.height())));
    }
    let line = |rect: Rect, alpha: f32| p.rect_filled(rect, SQUARE, s::MENU.gamma_multiply(alpha));
    line(rect.with_max_x(rect.left() + 1.0), 0.6);
    line(rect.with_min_x(rect.right() - 1.0), 0.3);
    line(Rect::from_min_max(pos2(rect.left(), rect.top() + HEADER_HIGH - 1.0), pos2(rect.right(), rect.top() + HEADER_HIGH)), 0.45);

    let picture = Rect::from_min_size(rect.min + vec2(8.0, 18.0), Vec2::splat(48.0));
    let own = spot(ui, "own-picture", picture, t!("View Profile"));
    let k = over(ui, &own);
    ui.painter().add(egui::Shadow { offset: [1, 2], blur: 8, spread: 0, color: Color32::from_black_alpha(110) }.as_shape(picture, SQUARE));
    let grown = picture.expand(1.2 * k);
    if !w::paint_cover(ui, grown, &art::avatar(me.avatar_hash.as_deref()), SQUARE) {
        ui.painter().rect_filled(grown, SQUARE, s::MENU);
    }
    ui.painter().rect_filled(grown, SQUARE, Color32::from_white_alpha((20.0 * k) as u8));
    s::focus(ui, &own, picture, SQUARE);

    // The cog, where Steam's file has it. The desktop client leaves it out, so
    // it shows only while the pointer is in the header or the keyboard on it.
    let spot_of_cog = Rect::from_center_size(pos2(rect.right() - 19.0, rect.top() + 52.0), Vec2::splat(24.0));
    let cog = spot(ui, "cog", spot_of_cog, t!("Manage friends list settings"));
    if ui.rect_contains_pointer(rect.with_max_y(rect.top() + HEADER_HIGH)) || cog.has_focus() {
        glyphs::paint(ui, spot_of_cog.shrink(3.0), glyphs::COG, w::mix(hex(0x7c858a), hex(0xc5d0d4), over(ui, &cog)));
    }
    s::focus(ui, &cog, spot_of_cog, 2);
    if hand(cog).on_hover_text(t!("Manage friends list settings")).clicked() {
        cx.go("settings", "friends".into());
    }

    let name = if cx.state.persona_name.is_empty() { &me.name } else { &cx.state.persona_name };
    let (color, soft) = (tone(me).name, tone(me).line);
    let left = picture.right() + 8.0;
    let words = cut(ui, name, w::font_medium(16.0), (rect.right() - 104.0 - left).max(40.0).max(rect.width() - 100.0 - left));
    let line = s::galley(ui.painter(), pos2(left, rect.top() + 34.0), Align::Min, words, color);
    let state = state_word(cx.state, me);
    s::line(ui.painter(), pos2(left, rect.top() + 51.0), Align::Min, &state, w::font(12.5), soft);

    let button = Rect::from_min_max(pos2(left - 4.0, rect.top() + 24.0), pos2(line.right() + 20.0, rect.top() + 60.0));
    let resp = spot(ui, "own-state", button, name);
    let k = over(ui, &resp);
    let tip = pos2(line.right() + 12.0, rect.top() + 34.0);
    s::arrow_down(&ui.painter().clone(), tip, color.gamma_multiply(0.5 + 0.5 * k));
    s::focus(ui, &resp, button, 2);
    let resp = hand(resp);
    menu::own(&resp, cx, me, tip);
    if hand(own).clicked() {
        cx.go("profile", me.steam_id.to_string());
    }
}

/// "Friends" with the search and the two buttons.
fn friends_bar(ui: &mut Ui, view: &mut State, cx: &mut Cx, bar: Rect) {
    ui.painter().rect_filled(bar, SQUARE, BAR);
    let waiting = cx.state.friends.values().filter(|r| **r == Relationship::RequestRecipient).count() + cx.state.clans.values().filter(|r| **r == ClanRelationship::Invited).count();
    let y = bar.top() + 13.5;
    let button = |ui: &Ui, id: &str, x: f32, name: &str| spot(ui, id, Rect::from_center_size(pos2(bar.right() - x, bar.center().y), vec2(24.0, 26.0)), name);

    let add = button(ui, "add-friend", 16.0, t!("Add a friend|steam"));
    let k = over(ui, &add);
    let at = Rect::from_center_size(pos2(bar.right() - 16.0, y), Vec2::splat(20.0));
    glyphs::paint(ui, at, glyphs::FRIEND, w::mix(hex(0x788a92), hex(0xaac2cc), k));
    let plus = Rect::from_center_size(at.min + vec2(13.5, 14.0), Vec2::splat(11.4));
    ui.painter().circle_filled(plus.center(), 6.7, BAR);
    glyphs::paint(ui, plus, glyphs::PLUS_ROUND, w::mix(PALE, Color32::WHITE, k));
    s::focus(ui, &add, add.rect, 2);
    if s::tip_under(hand(add), t!("Add a friend|steam")).clicked() {
        cx.go("community", "add".into());
    }

    let name = if waiting == 1 { t!("{n} incoming request", n = waiting) } else { t!("{n} incoming requests", n = waiting) };
    let ask = button(ui, "requests", 46.5, &name);
    let k = over(ui, &ask);
    let rest = if waiting > 0 || view.requests { AMBER } else { hex(0x788a92) };
    let at = Rect::from_center_size(pos2(bar.right() - 46.5, y), Vec2::splat(20.0));
    glyphs::paint(ui, at, glyphs::FRIEND_ASKS, w::mix(rest, hex(0xaac2cc), k));
    if waiting > 0 {
        let at = at.center() + vec2(0.5, 5.0);
        s::line(ui.painter(), at, Align::Center, &waiting.min(99).to_string(), w::font_bold(9.0), hex(0x22252b));
    }
    s::focus(ui, &ask, ask.rect, 2);
    if s::tip_under(hand(ask), &name).clicked() {
        view.requests = !view.requests;
    }

    let look = button(ui, "search", 77.5, t!("Search my friends list"));
    let field = Rect::from_min_max(pos2(if view.search.is_some() { bar.left() + 4.0 } else { bar.left() + 98.0 }, bar.top() + 3.0), pos2(look.rect.right(), bar.bottom() - 3.0));
    let title = Rect::from_min_max(bar.min, pos2(field.left().max(bar.left() + 98.0), bar.bottom()));
    let mut toggle = false;
    if let Some(text) = &mut view.search {
        ui.painter().rect_filled(field, 2, hex(0x393d45));
        let id = field_id(ui);
        let mut inner = ui.new_child(UiBuilder::new().max_rect(field.with_max_x(look.rect.left()).shrink2(vec2(8.0, 0.0))));
        inner.visuals_mut().weak_text_color = Some(s::TEXT_DIM);
        let edit = egui::TextEdit::singleline(text).id(id).hint_text(t!("Search Friends")).font(w::font(14.0)).text_color(Color32::WHITE).frame(egui::Frame::NONE).margin(0);
        let row = Rect::from_center_size(inner.max_rect().center(), vec2(inner.max_rect().width(), 19.0));
        let resp = inner.put(row, edit.desired_width(f32::INFINITY));
        w::autofocus(&resp, true);
        let resp = w::EditMenu::with_edit_menu(resp);
        toggle = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Escape));
        if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
            // Enter opens the chat with the first one and empties the field.
            let name = std::mem::take(text);
            if let Some(first) = Some(name.trim()).filter(|n| !n.is_empty()).and_then(|n| found(cx.state, n).first().map(|p| p.steam_id)) {
                cx.asked.push(Ask::Chat(ChatTarget::Friend(first)));
            }
            resp.request_focus();
        }
    } else {
        let resp = spot(ui, "search-title", title, t!("Search my friends list"));
        let k = over(ui, &resp).max(over(ui, &look));
        ui.painter().rect_filled(field.with_min_y(bar.top() + 2.0), SQUARE, hex(0x393d45).gamma_multiply(k));
        let words = s::capitals(ui.painter(), t!("Friends|steam"), w::font_medium(13.0), 0.3, PALE);
        s::galley(ui.painter(), pos2(bar.left() + 16.0, bar.center().y), Align::Min, words, PALE);
        toggle |= hand(resp).clicked();
    }
    let k = over(ui, &look);
    let closes = view.search.is_some();
    let glyph = if closes { glyphs::CLOSE } else { glyphs::LOOK };
    let size = if closes { 12.0 } else { 14.0 };
    glyphs::paint(ui, Rect::from_center_size(pos2(look.rect.center().x, y), Vec2::splat(size)), glyph, w::mix(PALE, Color32::WHITE, k));
    s::focus(ui, &look, look.rect, 2);
    let tip = if closes { t!("Close") } else { t!("Search my friends list") };
    if s::tip_under(hand(look), tip).clicked() | toggle {
        view.search = if closes { None } else { Some(String::new()) };
        view.requests = false;
    }
}

/// What the window shows while the player is not on the friends network.
fn signed_out(ui: &mut Ui, cx: &Cx, rect: Rect) {
    ui.painter().rect_filled(rect, SQUARE, hex(0x23262c));
    let chosen = cx.state.link == Link::Online;
    let mut ui = ui.new_child(UiBuilder::new().max_rect(rect.shrink2(vec2(24.0, 0.0))));
    ui.set_clip_rect(rect);
    ui.spacing_mut().item_spacing.y = 0.0;
    ui.add_space(17.0);
    let paragraph = |ui: &mut Ui, text: &str, capitals: bool| {
        let (font, color, high) = if capitals { (w::font(14.0), hex(0xffae00), 21.0) } else { (w::font(12.0), hex(0x969696), 20.0) };
        let extra_letter_spacing = if capitals { 0.3 } else { 0.0 };
        let text = if capitals { text.to_uppercase() } else { text.to_owned() };
        let mut job = egui::text::LayoutJob::single_section(text, egui::TextFormat { line_height: Some(high), extra_letter_spacing, ..egui::TextFormat::simple(font, color) });
        job.wrap.max_width = ui.available_width();
        job.halign = if capitals { Align::Center } else { Align::Min };
        let words = ui.painter().layout_job(job);
        let (at, _) = ui.allocate_exact_size(vec2(ui.available_width(), words.size().y), Sense::hover());
        ui.painter().galley(if capitals { at.center_top() } else { at.min }, words, color);
    };
    paragraph(&mut ui, t!("Signed Out of Friends & Chat"), true);
    ui.add_space(17.0);
    let why = if chosen {
        t!("You are offline. Sign in to see your friends and to chat.")
    } else {
        t!("Offline Mode has no friends list and no chat. Go online to use them.")
    };
    paragraph(&mut ui, why, false);
    ui.add_space(33.0);
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 32.0), Sense::click());
    let label = t!("Sign In|steam");
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, label));
    let k = over(&ui, &resp);
    w::gradient_rounded(ui.painter(), rect, hex(0x16a2fd), w::mix(hex(0x3a45e9), hex(0x16a2fd), 0.6 * k), true, CornerRadius::same(2));
    let words = s::capitals(ui.painter(), label, w::font(13.0), 0.3, Color32::WHITE);
    s::galley(ui.painter(), rect.center(), Align::Center, words, Color32::WHITE);
    s::focus(&ui, &resp, rect, 2);
    if hand(resp).clicked() {
        cx.client.send(if chosen { Command::SetPersonaState(PersonaState::Online) } else { Command::GoOnline });
    }
}

// ---------- the groups of friends ----------

/// A group of friends, as the list has them from top to bottom.
struct Group<'a> {
    /// The name under which it stays folded.
    key: String,
    title: String,
    kind: Kind,
    people: Vec<Cow<'a, Persona>>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    Unread,
    /// Friends in the same game.
    Game(AppId),
    /// Friends alone in their game.
    Alone,
    /// One of the player's own categories.
    Category(i32),
    Online,
    Offline,
    /// What a search has found: without a title.
    Found,
}

/// Steam's order within a group: in a game, online, offline, by name. Who is
/// away comes after the others in a game and online.
pub(super) fn rank(p: &Persona) -> (u8, bool, String) {
    let state = if p.in_game() { 0 } else if p.state == PersonaState::Offline { 2 } else { 1 };
    (state, away(p), p.display_name().to_lowercase())
}

pub(super) fn away(p: &Persona) -> bool {
    matches!(p.state, PersonaState::Away | PersonaState::Snooze)
}

/// The friends that a search for `text` finds, in one list.
fn found<'a>(state: &'a Steam, text: &str) -> Vec<&'a Persona> {
    let has = |name: &str| model::contains_ignore_case(name, text);
    let mut people: Vec<&Persona> = state.friend_refs().into_iter().filter_map(|(_, p)| p).filter(|p| has(&p.name) || p.nickname.as_deref().is_some_and(has)).collect();
    people.sort_by_cached_key(|p| rank(p));
    people
}

fn sort_groups<'a>(state: &'a Steam, saved: &Saved) -> Vec<Group<'a>> {
    let friends: Vec<&Persona> = state.friend_refs().into_iter().filter_map(|(_, p)| p).collect();
    let mut games: HashMap<AppId, Vec<Cow<Persona>>> = HashMap::new();
    let (mut alone, mut online, mut offline) = (Vec::new(), Vec::new(), Vec::new());
    for p in friends.iter().copied().map(Cow::Borrowed) {
        match p.game_app_id {
            Some(app) => games.entry(app).or_default().push(p),
            None if p.in_game() => alone.push(p),
            None if p.state == PersonaState::Offline => offline.push(p),
            None => online.push(p),
        }
    }
    let single = games.values().filter(|g| g.len() == 1).count();
    // One friend alone in a game gets a title with the game, as a group does.
    let named = if single == 1 && alone.is_empty() { 1 } else { 2 };
    let mut out: Vec<Group> = Vec::new();
    for (app, people) in games {
        let name = state.app_name(app).map(String::from).or_else(|| people[0].game_name.clone());
        match name {
            Some(title) if people.len() >= named => out.push(Group { key: format!("game:{app}"), title, kind: Kind::Game(app), people }),
            _ => alone.extend(people),
        }
    }
    out.sort_by(|a, b| b.people.len().cmp(&a.people.len()).then_with(|| model::cmp_ignore_case(&a.title, &b.title)));
    let title = if out.is_empty() { t!("In Game|steam") } else { t!("Other Games") };
    out.push(Group { key: "alone".into(), title: title.into(), kind: Kind::Alone, people: alone });
    for c in &state.friend_categories {
        let people = friends.iter().copied().filter(|p| c.members.contains(&p.steam_id)).map(Cow::Borrowed).collect();
        out.push(Group { key: format!("category:{}", c.id), title: c.name.clone(), kind: Kind::Category(c.id), people });
    }
    out.push(Group { key: "online".into(), title: t!("Online Friends").into(), kind: Kind::Online, people: online });
    out.push(Group { key: "offline".into(), title: t!("Offline").into(), kind: Kind::Offline, people: offline });
    for g in &mut out {
        g.people.sort_by_cached_key(|p| rank(p));
    }
    if saved.offline_by_time && let Some(offline) = out.last_mut() {
        offline.people.sort_by_key(|p| std::cmp::Reverse(p.last_logoff));
    }
    // Everybody who wrote, friend or not, and the one who waits longest first.
    let calls = state.voice.incoming.iter().filter(|id| !state.unread.contains_key(id));
    let mut unread: Vec<SteamId> = state.unread.keys().chain(calls).copied().filter(|id| waiting(state, *id) > 0 && !state.is_blocked(*id)).collect();
    unread.sort_by_key(|id| (state.chats.get(id).and_then(|c| c.last()).map_or(0, |m| m.time), *id));
    let unread = unread.into_iter().map(|id| state.personas.get(&id).map_or_else(|| Cow::Owned(state.persona(id)), Cow::Borrowed)).collect();
    out.insert(0, Group { key: "unread".into(), title: t!("Unread Messages").into(), kind: Kind::Unread, people: unread });
    // A category stays in sight while it is empty: it can be managed there.
    out.retain(|g| !g.people.is_empty() || matches!(g.kind, Kind::Category(_)));
    out
}

/// The ground of a list: lit in the upper half, with a shadow at both ends.
fn ground(p: &Painter, rect: Rect) {
    let reach = vec2(rect.width() * 0.5, rect.height() * 0.7) * std::f32::consts::SQRT_2;
    let light = rect.lerp_inside(vec2(0.5, 0.3));
    p.add(s::shaded(rect, 12, 24, 0.0, |at| {
        let d = ((at - light) / reach).length();
        if d < 0.5 { w::mix(hex(0x212329), hex(0x1e2025), d * 2.0) } else { w::mix(hex(0x1e2025), hex(0x1c1d22), d * 2.0 - 1.0) }
    }));
}

pub(super) fn end_shadows(p: &Painter, rect: Rect) {
    let dark = Color32::from_black_alpha(88);
    let high = 20.0_f32.min(rect.height() / 2.0);
    w::gradient(p, rect.with_max_y(rect.top() + high), dark, Color32::TRANSPARENT, false);
    w::gradient(p, rect.with_min_y(rect.bottom() - high), Color32::TRANSPARENT, dark, false);
}

/// A scroll area over `rect` whose bar shows only while the pointer is there.
fn scroll(ui: &mut Ui, id: &str, rect: Rect, always: bool, add: impl FnOnce(&mut Ui)) {
    let mut inner = ui.new_child(UiBuilder::new().id_salt(id).max_rect(rect));
    inner.set_clip_rect(rect.intersect(ui.clip_rect()));
    if !always && !ui.rect_contains_pointer(rect) {
        inner.visuals_mut().widgets.inactive.bg_fill = Color32::TRANSPARENT;
    }
    inner.spacing_mut().item_spacing = Vec2::ZERO;
    // The bar keeps 4 points from both ends.
    ScrollArea::vertical().id_salt(id).auto_shrink(false).max_height(rect.height()).scroll_bar_rect(rect.shrink2(vec2(0.0, 4.0))).show(&mut inner, add);
}

fn friends(ui: &mut Ui, view: &mut State, cx: &mut Cx, rect: Rect) {
    ground(ui.painter(), rect);
    let search = view.search.as_deref().unwrap_or_default().trim().to_owned();
    let state = cx.state;
    let groups = if search.is_empty() {
        sort_groups(state, cx.saved)
    } else {
        vec![Group { key: String::new(), title: String::new(), kind: Kind::Found, people: found(state, &search).into_iter().map(Cow::Borrowed).collect() }]
    };
    let empty_place = ui.interact(rect, ui.scope_id().with("friends-ground"), Sense::click());
    scroll(ui, "friends", rect, false, |ui| {
        if search.is_empty() {
            favorites(ui, view, cx);
        }
        if state.friend_count() == 0 && search.is_empty() {
            note(ui, if state.friends_loaded { t!("You have no friends on Steam yet.") } else { t!("Friends Network Loading...") });
        }
        if groups.first().is_some_and(|g| g.kind == Kind::Found && g.people.is_empty()) {
            nobody(ui, &search);
        }
        if !search.is_empty() {
            ui.add_space(8.0);
        }
        let top = ui.cursor().top();
        for group in &groups {
            let first = ui.cursor().top() == top;
            section(ui, view, cx, group, first);
        }
        ui.add_space(8.0);
    });
    end_shadows(ui.painter(), rect);
    menu::ground(&empty_place, cx);
}

fn note(ui: &mut Ui, text: &str) {
    egui::Frame::new().inner_margin(15).show(ui, |ui| ui.label(w::text(text, 14.0, hex(0x898989))));
}

/// What a search says that finds nobody.
fn nobody(ui: &mut Ui, search: &str) {
    egui::Frame::new().inner_margin(15).show(ui, |ui| {
        let color = hex(0x898989);
        ui.label(w::text(t!("no results found for '{name}'", name = search), 14.0, color));
        ui.add_space(20.0);
        ui.label(w::text(t!("Looking for someone who is not here?"), 14.0, color));
        let link = ui.add(egui::Label::new(w::text_bold(t!("Search across all of Steam"), 14.0, hex(0x969696)).underline()).sense(Sense::click()));
        if hand(link).clicked() {
            crate::links::open_http("https://steamcommunity.com/search/users/");
        }
    });
}

/// One group: its line, its title and, unless it is folded, its friends.
fn section(ui: &mut Ui, view: &mut State, cx: &mut Cx, group: &Group, first: bool) {
    let folded = cx.saved.folded.contains(&group.key);
    let (top, wide) = (ui.cursor().min, ui.available_width());
    if group.kind != Kind::Found {
        let big = matches!(group.kind, Kind::Online | Kind::Offline);
        ui.add_space(if first { 0.0 } else if big { 7.0 } else { 3.0 });
        let game = matches!(group.kind, Kind::Game(_));
        // The first group has no line, which takes a point.
        let line = if first { 0.0 } else { 1.0 };
        let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 37.0 + line + if game { 2.0 } else { 0.0 }), Sense::click());
        resp.widget_info(|| WidgetInfo::selected(Role::Button, true, !folded, &group.title));
        let color = if group.kind == Kind::Online { hex(0x166282) } else { hex(0x3a3b3f) };
        ui.painter().rect_filled(rect.with_max_y(rect.top() + line), SQUARE, color);
        let y = rect.top() + 21.0 + line;
        let shown = (resp.hovered() || folded || resp.has_focus()) as u8 as f32;
        if shown > 0.0 {
            let color = if resp.hovered() { Color32::WHITE } else { GREY };
            sign(ui.painter(), pos2(rect.left() + 8.0, y), folded, color);
        }
        let mut left = rect.left() + 15.0;
        if let Kind::Game(app) = group.kind {
            game_icon(ui, cx.state, app, Rect::from_center_size(pos2(left + 11.0, y - 0.5), Vec2::splat(22.0)), 2);
            left += 33.0;
        }
        let counted = folded || big || group.kind == Kind::Unread;
        let count = format!("({})", group.people.len());
        let room = (rect.right() - left - if counted { 34.0 } else { 4.0 } - if group.kind == Kind::Offline { 30.0 } else { 0.0 }).max(20.0);
        let words = cut(ui, &group.title, w::font(14.0), room);
        let title = s::galley(ui.painter(), pos2(left, y), Align::Min, words, GROUP);
        if counted {
            s::line(ui.painter(), pos2(title.right() + 4.0, y), Align::Min, &count, w::font(12.0), GREY);
        }
        if group.kind == Kind::Offline && !folded {
            order_button(ui, cx, pos2(rect.right() - 20.0, y));
        }
        s::focus(ui, &resp, rect.shrink(2.0), SQUARE);
        follow_keyboard(ui, &resp);
        let resp = hand(resp);
        if resp.clicked() && !cx.saved.folded.remove(&group.key) {
            cx.saved.folded.insert(group.key.clone());
        }
        menu::group(&resp, cx, group.kind_of_menu());
    }
    for p in group.people.iter().filter(|_| !folded) {
        let look = match group.kind {
            Kind::Game(_) => Look { left: 44.0, own_game: true, ..Look::default() },
            Kind::Alone => Look { left: 44.0, icon: true, ..Look::default() },
            Kind::Unread => Look { unread: waiting(cx.state, p.steam_id), ..Look::default() },
            Kind::Category(id) => Look { category: Some(id), ..Look::default() },
            _ => Look::default(),
        };
        person(ui, view, cx, p, &group.key, look);
    }
    let area = Rect::from_min_max(top, pos2(top.x + wide, ui.cursor().top()));
    let place = ui.scope_id().with(("drop", &group.key));
    match group.kind {
        // A friend that is pulled from one category onto another moves.
        Kind::Category(to) => {
            let new = |id, _| !group.people.iter().any(|p| p.steam_id == id);
            if let Some((id, from, true)) = friend_over(ui, area, place, new) {
                edit_category(cx, to, vec![id], vec![]);
                if let Some(from) = from {
                    edit_category(cx, from, vec![], vec![id]);
                }
            }
        }
        // These two are for everybody without a category of their own.
        Kind::Online | Kind::Offline => {
            if let Some((id, Some(from), true)) = friend_over(ui, area, place, |_, from| from.is_some()) {
                edit_category(cx, from, vec![], vec![id]);
            }
        }
        _ => {}
    }
}

fn edit_category(cx: &Cx, id: i32, add: Vec<SteamId>, remove: Vec<SteamId>) {
    if let Some(c) = cx.state.friend_categories.iter().find(|c| c.id == id) {
        cx.client.send(Command::EditFriendCategory { id, name: c.name.clone(), add, remove });
    }
}

impl Group<'_> {
    fn kind_of_menu(&self) -> menu::Of {
        match self.kind {
            Kind::Game(app) => menu::Of::Game(app),
            Kind::Category(id) => menu::Of::Category(id),
            _ => menu::Of::Other,
        }
    }
}

/// Whether the offline friends stand by name or by the time they were last seen.
fn order_button(ui: &Ui, cx: &mut Cx, at: Pos2) {
    let by_time = cx.saved.offline_by_time;
    let tip = if by_time { t!("Sorting by most recent") } else { t!("Sorting alphabetically") };
    let resp = spot(ui, "offline-order", Rect::from_center_size(at, Vec2::splat(24.0)), tip);
    let color = w::mix(hex(0x666666), Color32::WHITE, over(ui, &resp));
    glyphs::paint(ui, Rect::from_center_size(at, Vec2::splat(16.0)), if by_time { glyphs::CLOCK_DOWN } else { glyphs::LETTERS_DOWN }, color);
    s::focus(ui, &resp, resp.rect, 2);
    if s::tip_under(hand(resp), tip).clicked() {
        cx.saved.offline_by_time = !by_time;
    }
}

/// Minus, or plus for what is folded, 8 points wide.
fn sign(p: &Painter, at: Pos2, plus: bool, color: Color32) {
    p.rect_filled(Rect::from_center_size(at, vec2(8.0, 1.0)), SQUARE, color);
    if plus {
        p.rect_filled(Rect::from_center_size(at, vec2(1.0, 8.0)), SQUARE, color);
    }
}

/// The icon of a game, or its wide picture for a game that is not in the library.
pub(super) fn game_icon(ui: &Ui, state: &Steam, app: AppId, rect: Rect, radius: u8) {
    let hash = state.apps.as_ref().and_then(|a| a.get(&app)).and_then(|a| a.icon.as_deref());
    let urls: Vec<String> = hash.map(|h| art::icon(app, h)).into_iter().chain([art::header(app)]).collect();
    let urls: Vec<&str> = urls.iter().map(String::as_str).collect();
    if !w::paint_cover_first(ui, rect, &urls, CornerRadius::same(radius)) {
        ui.painter().rect_filled(rect, radius, hex(0x030303));
    }
}

// ---------- one friend ----------

const ONLINE: Color32 = hex(0x6dcff6);

/// The colors of a person: name, what stands under it, the line beside the
/// picture.
pub(super) struct Tone {
    pub name: Color32,
    pub line: Color32,
    /// What a game tells about them.
    pub more: Color32,
    pub bar: Option<Color32>,
}

pub(super) fn tone(p: &Persona) -> Tone {
    match p.state {
        _ if p.in_game() => Tone { name: hex(0xe3ffc2), line: hex(if away(p) { 0x62813b } else { 0x91c257 }), more: hex(0x62813b), bar: Some(hex(0xa1f410)) },
        PersonaState::Offline => Tone { name: hex(0xa0a0a0), line: hex(0x6e6e6e), more: hex(0x6e6e6e), bar: None },
        _ => Tone { name: ONLINE, line: hex(0x4c91ac), more: hex(0x4c91ac), bar: Some(ONLINE) },
    }
}

/// The word for the state of a person who is not in a game.
pub(super) fn state_word(state: &Steam, p: &Persona) -> String {
    if p.in_game() {
        return game_name(state, p);
    }
    match (p.state, p.last_logoff) {
        // One's own state has no last time.
        (PersonaState::Offline, Some(at)) if at > 0 && p.steam_id != state.steam_id => t!("Last online {when}|steam", when = ui::ago(at)),
        (PersonaState::Away | PersonaState::Snooze, _) => t!("Away|steam").to_owned(),
        (other, _) => i18n::tr_dyn(other.label()),
    }
}

pub(super) fn game_name(state: &Steam, p: &Persona) -> String {
    let known = p.game_app_id.and_then(|id| state.app_name(id)).map(String::from);
    known.or_else(|| p.game_name.clone()).unwrap_or_else(|| t!("In-Game").to_owned())
}

/// How a row differs from that of a friend who is online.
#[derive(Default, Clone, Copy)]
struct Look {
    /// Where the picture stands; 0 for the usual place.
    left: f32,
    /// The title of the group is the game.
    own_game: bool,
    /// The icon of the game stands before the picture.
    icon: bool,
    unread: usize,
    /// What is free at the right end.
    free: f32,
    /// A request: without a menu of the game and without a light.
    request: bool,
    /// The category whose row this is.
    category: Option<i32>,
}

/// The picture of a person with the line of the state, in a row whose middle
/// is `y`. Returns where the text starts.
pub(super) fn picture(ui: &Ui, p: &Persona, left: f32, y: f32, bright: bool) -> f32 {
    let rect = Rect::from_min_size(pos2(left + 3.0, y - 15.0), vec2(31.0, 31.0));
    ui.painter().add(egui::Shadow { offset: [1, 1], blur: 4, spread: 0, color: Color32::from_black_alpha(120) }.as_shape(rect, SQUARE));
    if !w::paint_cover(ui, rect, &art::avatar(p.avatar_hash.as_deref()), SQUARE) {
        ui.painter().rect_filled(rect, SQUARE, s::MENU);
    }
    if !bright && p.state == PersonaState::Offline && !p.in_game() {
        ui.painter().rect_filled(rect, SQUARE, Color32::from_black_alpha(102));
    }
    if let Some(color) = tone(p).bar {
        // Steam's line lies between two points: one is full, those beside it are faint.
        let (full, faint) = if away(p) { (0.8, 0.18) } else { (1.0, 0.5) };
        let line = Rect::from_min_size(pos2(rect.right(), y - 15.0), vec2(1.0, 30.0));
        for (rect, alpha) in [(line.expand(1.0), faint), (line, full)] {
            state_line(ui.painter(), rect, color.gamma_multiply(alpha), away(p));
        }
    }
    left + 44.0
}

/// The line of a state, in dashes for somebody who is away.
pub(super) fn state_line(p: &Painter, rect: Rect, color: Color32, dashed: bool) {
    if !dashed {
        p.rect_filled(rect, SQUARE, color);
        return;
    }
    let mut y = rect.top();
    while y < rect.bottom() {
        p.rect_filled(Rect::from_min_size(pos2(rect.left(), y), vec2(rect.width(), 2.0)), SQUARE, color);
        y += 4.0;
    }
}

/// One friend, 44 points high with the space to the next one.
fn person(ui: &mut Ui, view: &mut State, cx: &mut Cx, p: &Persona, group: &str, look: Look) -> Rect {
    let (all, _) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::hover());
    let rect = Rect::from_min_size(pos2(all.left(), all.top().floor()), vec2(all.width(), 42.0));
    let id = ui.scope_id().with(("friend", group, p.steam_id));
    let resp = ui.interact(rect.with_max_x(rect.right() - look.free), id, Sense::click_and_drag());
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, p.display_name()));
    // The keyboard goes through all the rows, those out of sight as well.
    follow_keyboard(ui, &resp);
    if !ui.is_rect_visible(all) {
        return rect;
    }
    let open = egui::Popup::is_id_open(ui.ctx(), menu::popup_id(id));
    let lit = resp.hovered() || open;
    let c = tone(p);
    if lit && !look.request {
        let (r, g, b, a) = if p.in_game() { (0x27, 0x34, 0x24, 0x4d) } else if p.state == PersonaState::Offline { (0, 0, 0, 0x80) } else { (0x24, 0x34, 0x40, 0x4d) };
        ui.painter().rect_filled(rect, SQUARE, Color32::from_rgba_unmultiplied(r, g, b, a));
    }
    let y = rect.center().y;
    let left = rect.left() + if look.left > 0.0 { look.left } else { 12.0 };
    if look.icon {
        match p.game_app_id {
            Some(app) => game_icon(ui, cx.state, app, Rect::from_center_size(pos2(rect.left() + 26.0, y - 0.5), Vec2::splat(22.0)), 3),
            None => {
                let at = Rect::from_center_size(pos2(rect.left() + 26.0, y), vec2(22.0, 16.0));
                ui.painter().rect_filled(at, 2, hex(0x030303));
                s::line(ui.painter(), at.center(), Align::Center, "N/A", w::font(9.0), hex(0x555555));
            }
        }
    }
    let x = picture(ui, p, left, y, lit || look.request);
    let clip = rect.with_min_x(x).with_max_x(rect.right() - look.free - if look.unread > 0 { 30.0 } else { 0.0 });
    let painter = ui.painter().with_clip_rect(clip.intersect(ui.clip_rect()));
    let game = game_name(cx.state, p);
    let rich = p.rich_status.as_deref().filter(|r| !r.is_empty());
    // One line under the name, or two for a game that tells something.
    let (line, more) = match (p.in_game(), rich) {
        (true, Some(rich)) if look.own_game => (rich.to_owned(), None),
        (true, rich) => (game, rich),
        _ if look.request => (t!("Requesting to be Friends").to_owned(), None),
        _ => (state_word(cx.state, p), None),
    };
    // Only the words fade while somebody is away, and not those of a game.
    let faint = if away(p) && !p.in_game() { 0.5 } else { 1.0 };
    let (up, down) = match (p.in_game(), more.is_some()) {
        (_, true) => (10.0, 3.0),
        (true, false) => (7.0, 9.0),
        _ => (5.0, 11.0),
    };
    let mut end = s::line(&painter, pos2(x, y - up), Align::Min, main_name(p), w::font(14.0), c.name.gamma_multiply(faint)).right();
    if let Some(nick) = nickname(p) {
        end = s::line(&painter, pos2(end + 5.0, y - up), Align::Min, &format!("({nick})"), w::font(14.0), hex(0x666666).gamma_multiply(faint)).right();
    }
    if away(p) {
        glyphs::paint(ui, Rect::from_center_size(pos2((end + 10.0).min(clip.right() - 7.0), y - up - 1.0), Vec2::splat(12.0)), glyphs::SNOOZE, c.line.gamma_multiply(faint));
        end += 17.0;
    }
    s::line(&painter, pos2(x, y + down), Align::Min, &line, w::font(12.0), c.line.gamma_multiply(faint));
    if let Some(more) = more {
        s::line(&painter, pos2(x, y + 14.0), Align::Min, more, w::font(10.0), c.more);
    }
    if look.unread > 0 {
        count(ui.painter(), pos2(rect.right() - 16.0, y), look.unread);
    }
    let arrow = pos2((end + 8.0).min(clip.right() - 6.0), y - up);
    if (lit || resp.has_focus()) && !look.request {
        s::arrow_down(ui.painter(), arrow, c.line);
    }
    s::focus(ui, &resp, rect.shrink(2.0), SQUARE);

    // A click on the arrow opens the menu, a double click or Enter the chat.
    let on_arrow = resp.clicked_by(egui::PointerButton::Primary) && resp.interact_pointer_pos().is_some_and(|at| (at - arrow).abs().max_elem() < 9.0);
    let wants_menu = (on_arrow && !resp.double_clicked()) || (resp.has_focus() && ui.input(|i| i.key_pressed(egui::Key::F10) && i.modifiers.shift));
    if resp.double_clicked() || (resp.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))) {
        cx.asked.push(Ask::Chat(ChatTarget::Friend(p.steam_id)));
    }
    if cx.state.friends.get(&p.steam_id) == Some(&Relationship::Friend) {
        resp.dnd_set_drag_payload(Dragged::Friend { id: p.steam_id, from: look.category });
        if resp.dragged() {
            drag_ghost(ui, &p.display_name());
            view.card.close();
        }
    }
    let face = Rect::from_min_size(pos2(left, rect.top()), vec2(38.0, 42.0));
    view.card.hover(ui, p.steam_id, face, resp.hovered() && !open && !resp.dragged(), false);
    menu::friend(&resp, &mut view.menu, p.steam_id, wants_menu);
    rect
}

/// Scrolls to a row that the keyboard has come to.
pub(crate) fn follow_keyboard(ui: &Ui, resp: &Response) {
    if resp.gained_focus() && !ui.input(|i| i.pointer.any_down() || i.pointer.any_released()) {
        resp.scroll_to_me(None);
    }
}

/// The name by which Steam knows somebody.
pub(super) fn main_name(p: &Persona) -> &str {
    if p.name.is_empty() { p.nickname.as_deref().unwrap_or("…") } else { &p.name }
}

/// The player's own name for somebody, where it stands beside the other.
pub(super) fn nickname(p: &Persona) -> Option<&str> {
    p.nickname.as_deref().filter(|n| !n.is_empty() && !p.name.is_empty())
}

/// Somebody's name in `color` and the player's own one after it in brackets, in
/// at most `width` points.
pub(super) fn name_line(ui: &Ui, p: &Persona, font: egui::FontId, color: Color32, width: f32) -> std::sync::Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::simple_singleline(main_name(p).to_owned(), font.clone(), color);
    if let Some(nick) = nickname(p) {
        job.append(&format!(" ({nick})"), 0.0, egui::TextFormat::simple(font, hex(0x666666).gamma_multiply(color.a() as f32 / 255.0)));
    }
    job.wrap = egui::text::TextWrapping::truncate_at_width(width.max(0.0));
    ui.painter().layout_job(job)
}

/// How many messages of a friend wait. A call that nobody has answered counts
/// as one, as in Steam.
fn waiting(state: &Steam, id: SteamId) -> usize {
    state.unread.get(&id).copied().unwrap_or(0) + usize::from(voice::calls(state, id))
}

/// The number of unread messages.
pub(super) fn count(p: &Painter, at: Pos2, n: usize) {
    let glow = |rect: Rect| s::shaded(rect, 8, 8, 0.0, |p| hex(0xff9900).gamma_multiply(0.55 * (1.0 - (p - at).length() / 22.0).max(0.0)));
    p.add(glow(Rect::from_center_size(at, Vec2::splat(42.0))));
    s::line(p, at, Align::Center, &n.min(99).to_string(), w::font_bold(13.0), hex(0xffff00));
}

/// What can be pulled onto the favorites, and a friend also onto a category or
/// a group chat.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Dragged {
    /// `from`: the category out of which the friend is pulled.
    Friend { id: SteamId, from: Option<i32> },
    Chat(GroupChatId),
}

/// The friend that is pulled over `area` at this moment, and whether they are
/// let go there. `takes` says whether they can be. The place lights up.
fn friend_over(ui: &Ui, area: Rect, id: egui::Id, takes: impl Fn(SteamId, Option<i32>) -> bool) -> Option<(SteamId, Option<i32>, bool)> {
    let resp = ui.interact(area.intersect(ui.clip_rect()), id, Sense::hover());
    let Dragged::Friend { id, from } = *resp.dnd_hover_payload::<Dragged>()? else { return None };
    if !takes(id, from) {
        return None;
    }
    dashes(ui.painter(), area.shrink(2.0), Color32::from_rgba_unmultiplied(0, 0xd9, 0xff, 0x4d));
    Some((id, from, resp.dnd_release_payload::<Dragged>().is_some()))
}

fn drag_ghost(ui: &Ui, name: &str) {
    let Some(at) = ui.ctx().pointer_interact_pos() else { return };
    let p = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Tooltip, ui.scope_id().with("drag-ghost")));
    let words = p.layout_no_wrap(name.to_owned(), w::font(13.0), GROUP);
    let rect = Rect::from_min_size(at + vec2(12.0, 6.0), words.size() + vec2(16.0, 8.0));
    p.rect_filled(rect, 3, hex(0x3c4047));
    p.galley(rect.min + vec2(8.0, 4.0), words, GROUP);
}

// ---------- favorites ----------

fn favorites(ui: &mut Ui, view: &mut State, cx: &mut Cx) {
    let state = cx.state;
    let people: Vec<SteamId> = cx.favorites.iter().copied().filter(|id| state.friends.get(id) == Some(&Relationship::Friend)).collect();
    let chats: Vec<GroupChatId> = cx.saved.favorite_chats.iter().copied().filter(|id| state.chat_groups.contains_key(id)).collect();
    let pulled = egui::DragAndDrop::has_payload_of_type::<Dragged>(ui.ctx());
    let empty = people.is_empty() && chats.is_empty();
    if empty && cx.saved.hint_read && !pulled {
        return;
    }
    let top = ui.cursor().min;
    let width = ui.available_width();
    // Where what is pulled would go.
    let mut slot = 0;
    if empty {
        let words = {
            let mut job = egui::text::LayoutJob::simple(t!("Drop friends and chats here to keep them handy").into(), w::font(12.0), Color32::from_rgba_unmultiplied(0, 0xd9, 0xff, 0x80), width - 28.0);
            job.halign = Align::Center;
            ui.painter().layout_job(job)
        };
        let (all, _) = ui.allocate_exact_size(vec2(width, words.size().y + 34.0), Sense::hover());
        let frame = Rect::from_min_size(all.min + vec2(8.0, 8.0), vec2(width - 16.0, words.size().y + 16.0));
        dashes(ui.painter(), frame, Color32::from_rgba_unmultiplied(0, 0xd9, 0xff, 0x4d));
        ui.painter().galley(pos2(frame.center().x, frame.top() + 8.0), words, Color32::PLACEHOLDER);
        if !pulled {
            let label = s::capitals(ui.painter(), t!("Got It!"), w::font(10.0), 0.0, Color32::WHITE);
            let button = Rect::from_min_size(pos2(all.right() - label.size().x - 20.0, frame.bottom() - 5.0), vec2(label.size().x + 16.0, 15.0));
            let resp = spot(ui, "favorites-hint", button, t!("Got It!"));
            ui.painter().rect_filled(button, 3, w::mix(hex(0x185c6c), hex(0x3ba2b9), over(ui, &resp)));
            s::galley(ui.painter(), button.center(), Align::Center, label, Color32::WHITE);
            s::focus(ui, &resp, button, 3);
            cx.saved.hint_read |= hand(resp).clicked();
        }
    } else {
        let columns = (((width - 8.0) / 54.0) as usize).max(1);
        let rows = (people.len() + chats.len()).div_ceil(columns);
        let (all, _) = ui.allocate_exact_size(vec2(width, 72.0 * rows as f32 + 6.0), Sense::hover());
        let tile = |n: usize| Rect::from_min_size(all.min + vec2(4.0 + 54.0 * (n % columns) as f32, 4.0 + 72.0 * (n / columns) as f32), vec2(54.0, 72.0));
        for (n, id) in people.iter().enumerate() {
            favorite_friend(ui, view, cx, *id, tile(n));
        }
        for (n, id) in chats.iter().enumerate() {
            favorite_chat(ui, cx, *id, tile(people.len() + n));
        }
        if pulled {
            dashes(ui.painter(), all.shrink(2.0), Color32::from_rgba_unmultiplied(0, 0xd9, 0xff, 0x4d));
            if let Some(at) = ui.ctx().pointer_interact_pos().filter(|at| all.contains(*at)) {
                // Between which two tiles the pointer is.
                let column = (((at.x - all.left() - 4.0) / 54.0).round().max(0.0) as usize).min(columns);
                slot = column + columns * ((at.y - all.top() - 4.0) / 72.0).max(0.0) as usize;
                let line = tile(slot).left_top();
                ui.painter().rect_filled(Rect::from_min_size(line, vec2(1.0, 72.0)), SQUARE, Color32::from_rgb(0, 0xd9, 0xff));
            }
        }
    }
    let area = Rect::from_min_max(top, pos2(top.x + width, ui.cursor().top()));
    let resp = ui.interact(area, ui.scope_id().with("favorites"), Sense::hover());
    match resp.dnd_release_payload::<Dragged>().as_deref() {
        Some(Dragged::Friend { id, .. }) => put(cx.favorites, *id, people.get(slot..).unwrap_or_default()),
        Some(Dragged::Chat(id)) => put(&mut cx.saved.favorite_chats, *id, chats.get(slot.saturating_sub(people.len())..).unwrap_or_default()),
        _ => {}
    }
}

/// Puts `id` before the first other one of `after`, or at the end of the list.
fn put(list: &mut Vec<u64>, id: u64, after: &[u64]) {
    list.retain(|x| *x != id);
    let at = after.iter().find(|x| **x != id).and_then(|next| list.iter().position(|x| x == next));
    list.insert(at.unwrap_or(list.len()), id);
}

/// A frame of dashes with round corners.
fn dashes(p: &Painter, rect: Rect, color: Color32) {
    let mut path = Vec::new();
    egui::epaint::tessellator::path::rounded_rectangle(&mut path, egui::epaint::RoundedRect::new(rect, CornerRadius::same(6)));
    path.push(path[0]);
    p.extend(egui::Shape::dashed_line(&path, egui::Stroke::new(1.0, color), 3.0, 3.0));
}

/// The name under a favorite, which gets 48 points.
fn tile_name(ui: &Ui, tile: Rect, words: std::sync::Arc<egui::Galley>, color: Color32) {
    s::galley(ui.painter(), pos2(tile.center().x, tile.top() + 58.0), Align::Center, words, color);
}

fn favorite_friend(ui: &mut Ui, view: &mut State, cx: &mut Cx, id: SteamId, tile: Rect) {
    let p = cx.state.persona(id);
    let resp = ui.interact(tile, ui.scope_id().with(("favorite", id)), Sense::click_and_drag());
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, p.display_name()));
    resp.dnd_set_drag_payload(Dragged::Friend { id, from: None });
    if resp.dragged() {
        drag_ghost(ui, &p.display_name());
    }
    let k = over(ui, &resp);
    let face = Rect::from_center_size(pos2(tile.center().x, tile.top() + 25.0), Vec2::splat(43.0 + 3.0 * k));
    if !w::paint_cover(ui, face, &art::avatar(p.avatar_hash.as_deref()), SQUARE) {
        ui.painter().rect_filled(face, SQUARE, s::MENU);
    }
    let dim = if p.state == PersonaState::Offline { 102 } else if away(&p) { 128 } else { 0 };
    ui.painter().rect_filled(face, SQUARE, Color32::from_black_alpha((dim as f32 * (1.0 - k)) as u8));
    if let Some(color) = tone(&p).bar {
        state_line(ui.painter(), Rect::from_min_size(face.right_top(), vec2(2.0, face.height())), color, away(&p));
    }
    if let Some(app) = p.game_app_id {
        game_icon(ui, cx.state, app, Rect::from_min_size(face.right_bottom() - Vec2::splat(16.0), Vec2::splat(16.0)), 2);
    }
    let unread = waiting(cx.state, id);
    if unread > 0 {
        count(ui.painter(), face.right_bottom() - vec2(8.0, 8.0), unread);
    }
    let color = w::mix(tone(&p).name.gamma_multiply(if away(&p) { 0.5 } else { 1.0 }), Color32::WHITE, k);
    tile_name(ui, tile, name_line(ui, &p, w::font(12.0), color, 48.0), color);
    s::focus(ui, &resp, tile, 2);
    if resp.double_clicked() || (resp.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))) {
        cx.asked.push(Ask::Chat(ChatTarget::Friend(id)));
    }
    let open = egui::Popup::is_id_open(ui.ctx(), menu::popup_id(resp.id));
    view.card.hover(ui, id, face, resp.hovered() && !open && !resp.dragged(), false);
    menu::friend(&resp, &mut view.menu, id, false);
}

fn favorite_chat(ui: &mut Ui, cx: &mut Cx, id: GroupChatId, tile: Rect) {
    let Some(g) = cx.state.chat_groups.get(&id) else { return };
    let name = cx.state.group_display_name(g);
    let resp = ui.interact(tile, ui.scope_id().with(("favorite-chat", id)), Sense::click_and_drag());
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, &name));
    resp.dnd_set_drag_payload(Dragged::Chat(id));
    if resp.dragged() {
        drag_ghost(ui, &name);
    }
    let k = over(ui, &resp);
    chat_picture(ui, cx.state, g, Rect::from_center_size(pos2(tile.center().x, tile.top() + 25.0), Vec2::splat(44.0 + 3.0 * k)));
    if g.unread_count() > 0 {
        count(ui.painter(), pos2(tile.right() - 10.0, tile.top() + 40.0), g.unread_count() as usize);
    }
    tile_name(ui, tile, cut(ui, &name, w::font(12.0), 48.0), w::mix(GROUP, Color32::WHITE, k));
    s::focus(ui, &resp, tile, 2);
    if resp.clicked() {
        cx.asked.push(Ask::Chat(ChatTarget::Group(id)));
    }
    menu::chat(&resp, cx, g, &name);
}

// ---------- requests ----------

/// Who asks to be a friend, and who was asked, in place of the list.
fn requests(ui: &mut Ui, view: &mut State, cx: &mut Cx, rect: Rect) {
    ground(ui.painter(), rect);
    let state = cx.state;
    let who = |relation: Relationship| -> Vec<Persona> {
        let mut list: Vec<Persona> = state.friends.iter().filter(|(_, r)| **r == relation).map(|(id, _)| state.persona(*id)).collect();
        list.sort_by_cached_key(|p| p.display_name().to_lowercase());
        list
    };
    let (received, sent) = (who(Relationship::RequestRecipient), who(Relationship::RequestInitiator));
    view.answers.accept.retain(|id, _| received.iter().any(|p| p.steam_id == *id));
    view.answers.block.retain(|id| view.answers.accept.get(id) == Some(&false));
    let groups = groups::invitations(state);
    scroll(ui, "requests", rect, false, |ui| {
        if !groups.is_empty() {
            let (head, _) = ui.allocate_exact_size(vec2(ui.available_width(), 32.0), Sense::hover());
            s::line(ui.painter(), pos2(head.left() + 16.0, head.top() + 18.0), Align::Min, t!("Incoming Steam Group Invites"), w::font(14.0), AMBER);
            groups.iter().for_each(|id| group_invite(ui, cx, *id));
            ui.add_space(6.0);
        }
        let title = |ui: &mut Ui, text: &str| {
            let (at, _) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::hover());
            s::line(ui.painter(), pos2(at.left() + 16.0, at.top() + 22.0), Align::Min, text, w::font(14.0), AMBER);
            at
        };
        let head = title(ui, t!("Incoming Friend Requests"));
        let back = spot(ui, "requests-back", Rect::from_center_size(pos2(head.right() - 8.0, head.top() + 21.0), Vec2::splat(24.0)), t!("Back to Friends"));
        let k = over(ui, &back);
        glyphs::paint(ui, Rect::from_center_size(back.rect.center() - vec2(0.0, 2.0 * k), Vec2::splat(13.0)), glyphs::TO_TOP, w::mix(hex(0xdaa81f), hex(0xfce3a0), k));
        s::focus(ui, &back, back.rect, 2);
        if s::tip_under(hand(back), t!("Back to Friends")).clicked() {
            view.requests = false;
        }
        for p in &received {
            request(ui, view, cx, p);
        }
        if received.is_empty() {
            if groups.is_empty() {
                note(ui, t!("No pending invites"));
            }
        } else {
            answer(ui, view, cx, &received);
        }
        if !sent.is_empty() {
            ui.add_space(8.0);
            title(ui, t!("Invitations Sent"));
            for p in &sent {
                person(ui, view, cx, p, "sent", Look::default());
            }
        }
    });
    end_shadows(ui.painter(), rect);
}

/// A Steam group that invites, with how many are in it and the two choices.
fn group_invite(ui: &mut Ui, cx: &mut Cx, id: SteamId) {
    let (group, name) = (cx.state.persona(id), groups::name_of(cx.state, id));
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 42.0), Sense::hover());
    let row = row.shrink2(vec2(0.0, 2.0));
    let choices = row.with_min_x(row.right() - 86.0);
    let place = row.with_max_x(choices.left());
    let resp = spot(ui, &format!("group-{id}"), place, &name);
    let k = over(ui, &resp);
    let picture = Rect::from_center_size(pos2(row.left() + 30.0, row.center().y), Vec2::splat(31.0));
    if !w::paint_cover(ui, picture, &art::avatar(group.avatar_hash.as_deref()), SQUARE) {
        ui.painter().rect_filled(picture, SQUARE, hex(0x383c43));
    }
    let left = row.left() + 54.0;
    let clip = ui.painter().with_clip_rect(place.intersect(ui.clip_rect()));
    s::line(&clip, pos2(left, row.center().y - 7.0), Align::Min, &name, w::font(14.0), w::mix(hex(0xcccccc), Color32::WHITE, k));
    if let Some((members, online, in_game)) = cx.state.clan_counts.get(&id).copied() {
        let mut x = left;
        for (n, label, dot, color) in [(members, t!("{n} Members|group", n = members), Color32::WHITE, hex(0x888888)), (online, online.to_string(), hex(0x6dcff6), hex(0x6dcff6).gamma_multiply(0.7)), (in_game, in_game.to_string(), hex(0xa1f410), hex(0xa1f410).gamma_multiply(0.7))] {
            if n > 0 {
                clip.circle_filled(pos2(x + 2.0, row.center().y + 9.0), 2.0, dot);
                x = s::line(&clip, pos2(x + 7.0, row.center().y + 9.0), Align::Min, &label.to_uppercase(), w::font(10.0), color).right() + 16.0;
            }
        }
    }
    s::focus(ui, &resp, place, 2);
    if hand(resp).clicked() {
        cx.go("group", id.to_string());
    }
    let (waiting, lost) = groups::changing(ui.ctx(), cx.state, id);
    cx.actions.extend(lost.map(|why| Action::Toast(i18n::tr_dyn(why))));
    for (accept, y, label, tip) in [(true, -9.0, t!("Accept"), t!("Accept Invite")), (false, 9.0, t!("Decline"), t!("Ignore Invite"))] {
        let at = Rect::from_center_size(choices.center() + vec2(0.0, y), vec2(choices.width() - 12.0, 18.0));
        let resp = spot(ui, &format!("group-{accept}-{id}"), at, tip);
        let rest = if waiting { hex(0x555555) } else { w::mix(hex(0x888888), hex(0xeeeeee), over(ui, &resp)) };
        s::line(ui.painter(), pos2(at.right(), at.center().y), Align::Max, label, w::font(13.0), rest);
        s::focus(ui, &resp, at, 2);
        if s::tip_under(hand(resp), tip).clicked()
            && let Some(command) = groups::change_place(cx.state, id, client::hub::Request::AnswerGroupInvite { group: id, accept })
        {
            cx.client.send(command);
        }
    }
}

/// Somebody who asks to be a friend, with the two choices.
fn request(ui: &mut Ui, view: &mut State, cx: &mut Cx, p: &Persona) {
    let row = person(ui, view, cx, p, "received", Look { request: true, free: 76.0, ..Look::default() });
    let chosen = view.answers.accept.get(&p.steam_id).copied();
    let y = row.center().y;
    if chosen == Some(false) {
        // The row gives way to the question whether to hear of them again.
        ui.painter().rect_filled(row.with_max_x(row.right() - 76.0), SQUARE, hex(0x1d1f24).gamma_multiply(0.93));
        let block = view.answers.block.contains(&p.steam_id);
        let place = Rect::from_min_max(pos2(row.left() + 12.0, row.top()), pos2(row.right() - 78.0, row.bottom()));
        let resp = spot(ui, &format!("block-{}", p.steam_id), place, t!("Block User?"));
        let square = Rect::from_center_size(pos2(row.left() + 30.0, y), Vec2::splat(22.0));
        ui.painter().rect(square, 2, hex(0x4e1f1f), egui::Stroke::new(1.0, if resp.hovered() { hex(0x975555) } else { hex(0x7a2d2d) }), egui::StrokeKind::Inside);
        if block {
            glyphs::paint(ui, square.shrink(4.0), glyphs::DONE, hex(0xdd3322));
        }
        let clip = ui.painter().with_clip_rect(place.intersect(ui.clip_rect()));
        s::line(&clip, pos2(square.right() + 13.0, y - 7.0), Align::Min, t!("Block User?"), w::font(14.0), hex(0xc9c9c9));
        s::line(&clip, pos2(square.right() + 13.0, y + 9.0), Align::Min, t!("Ignore further requests"), w::font(12.0), hex(0x747474));
        s::focus(ui, &resp, square, 2);
        if hand(resp).clicked() && !view.answers.block.remove(&p.steam_id) {
            view.answers.block.insert(p.steam_id);
        }
    }
    for (accept, x, glyph, color, tip) in [(false, 20.0, glyphs::CLOSE, hex(0xdd3322), t!("Ignore Request")), (true, 52.0, glyphs::DONE, hex(0x22dd33), t!("Accept Request"))] {
        let at = Rect::from_center_size(pos2(row.right() - x, y), Vec2::splat(24.0));
        let resp = spot(ui, &format!("{accept}-{}", p.steam_id), at, tip);
        let on = chosen == Some(accept);
        let dead = chosen == Some(!accept);
        if dead {
            ui.painter().circle_stroke(at.center(), 11.5, egui::Stroke::new(1.0, hex(0x555555)));
        } else {
            ui.painter().circle_filled(at.center(), 12.0, if on || resp.hovered() { hex(0x4f5764) } else { hex(0x3d434d) });
        }
        glyphs::paint(ui, at.shrink(6.5), glyph, if dead { hex(0x444444) } else { color });
        s::focus(ui, &resp, at, 12);
        if s::tip_under(hand(resp), tip).clicked() {
            if on { view.answers.accept.remove(&p.steam_id) } else { view.answers.accept.insert(p.steam_id, accept) };
        }
    }
}

/// "Confirm" and "Ignore All" under the requests.
fn answer(ui: &mut Ui, view: &mut State, cx: &mut Cx, received: &[Persona]) {
    let (all, _) = ui.allocate_exact_size(vec2(ui.available_width(), 52.0), Sense::hover());
    let wide = (all.width() - 28.0) / 2.0;
    let ready = !view.answers.accept.is_empty();
    let button = |n: f32| Rect::from_min_size(all.min + vec2(10.0 + n * (wide + 8.0), 14.0), vec2(wide, 29.0));
    let confirm = spot(ui, "confirm-requests", button(0.0), t!("Confirm"));
    let color = if !ready { hex(0x969696).gamma_multiply(0.5) } else { Color32::WHITE };
    if ready {
        let k = over(ui, &confirm);
        w::gradient(ui.painter(), confirm.rect, w::mix(hex(0x3366ff), hex(0x11aaff), k), hex(0x3366ff), true);
    }
    s::line(ui.painter(), confirm.rect.center(), Align::Center, t!("Confirm"), w::font(14.0), color);
    s::focus(ui, &confirm, confirm.rect, 0);
    if ready && hand(confirm).clicked() {
        for (id, accept) in std::mem::take(&mut view.answers.accept) {
            cx.client.send(if accept { Command::AddFriend { steam_id: id } } else { Command::RemoveFriend { steam_id: id } });
        }
        for id in std::mem::take(&mut view.answers.block) {
            cx.client.send(Command::BlockFriend { steam_id: id, block: true });
        }
    }
    let ignore = spot(ui, "ignore-requests", button(1.0), t!("Ignore All"));
    ui.painter().rect_filled(ignore.rect, SQUARE, w::mix(hex(0x3d434d), hex(0x464d5a), over(ui, &ignore)));
    s::line(ui.painter(), ignore.rect.center(), Align::Center, t!("Ignore All"), w::font(14.0), hex(0xdfe3e6));
    s::focus(ui, &ignore, ignore.rect, 0);
    if hand(ignore).clicked() {
        cx.asked.push(Ask::Dialog(Dialog::IgnoreAll(received.iter().map(|p| p.steam_id).collect())));
    }
}

// ---------- group chats ----------

/// The lower part of the window. `most` is what the chats need or may take.
fn group_chats(ui: &mut Ui, view: &mut State, cx: &mut Cx, rect: Rect, most: f32) {
    let bar = rect.with_max_y(rect.top() + BAR_HIGH);
    let list = rect.with_min_y(bar.bottom());
    let folded = cx.saved.chats_folded;
    // The bar can be pulled to give the chats more room or less.
    let pull = ui.interact(bar, ui.scope_id().with("chats-bar"), Sense::drag());
    if pull.drag_started() && folded {
        cx.saved.chats_folded = false;
        cx.saved.chats_high = 0.0;
    }
    if pull.dragged() {
        cx.saved.chats_high = (list.height() - pull.drag_delta().y).clamp(0.0, most);
    }
    if pull.drag_stopped() && cx.saved.chats_high < CHAT_ROW / 2.0 {
        cx.saved.chats_folded = true;
        cx.saved.chats_high = Saved::default().chats_high;
    }
    let lit = ui.rect_contains_pointer(bar);
    ui.painter().rect_filled(bar, SQUARE, if lit { hex(0x4a515c) } else { BAR });
    pull.on_hover_cursor(egui::CursorIcon::ResizeVertical);
    let news = cx.state.chat_groups.values().any(|g| g.unread_count() > 0);

    let fold = spot(ui, "fold-chats", Rect::from_min_size(bar.min, vec2(16.0, BAR_HIGH)), if folded { t!("Expand chats list") } else { t!("Collapse chats list") });
    let rest = if folded && news { hex(0xffff00) } else { PALE.gamma_multiply(0.8) };
    let at = Rect::from_center_size(pos2(bar.left() + 8.0, bar.top() + 15.0), Vec2::splat(8.5));
    glyphs::paint(ui, at, if folded { glyphs::FOLD } else { glyphs::UNFOLD }, w::mix(rest, Color32::WHITE, over(ui, &fold)));
    s::focus(ui, &fold, fold.rect.shrink(1.0), 0);
    if s::tip_under(hand(fold), if folded { t!("Expand chats list") } else { t!("Collapse chats list") }).clicked() {
        cx.saved.chats_folded = !folded;
    }
    let words = s::capitals(ui.painter(), t!("Group Chats|steam"), w::font_medium(13.0), 0.3, PALE);
    s::galley(ui.painter(), pos2(bar.left() + 16.0, bar.center().y), Align::Min, words, PALE);

    let new = spot(ui, "new-chat", Rect::from_center_size(pos2(bar.right() - 17.0, bar.top() + 14.0), Vec2::splat(24.0)), t!("Create a group chat"));
    let color = w::mix(PALE, Color32::WHITE, over(ui, &new));
    glyphs::paint(ui, Rect::from_center_size(new.rect.center() - vec2(0.0, 0.5), Vec2::splat(18.0)), glyphs::NEW_CHAT, color);
    s::focus(ui, &new, new.rect, 2);
    if s::tip_under(hand(new), t!("Create a group chat")).clicked() {
        cx.groups.open_create();
    }
    if list.height() < 1.0 {
        return;
    }

    let light = list.lerp_inside(vec2(0.2, 0.3));
    let reach = vec2(list.width() * 0.8, list.height() * 0.7) * std::f32::consts::SQRT_2;
    ui.painter().add(s::shaded(list, 16, 8, 0.0, |at| w::mix(hex(0x252e38), hex(0x20242b), ((at - light) / reach).length())));
    let state = cx.state;
    scroll(ui, "chats", list, true, |ui| {
        if state.chat_groups.is_empty() {
            no_chats(ui, cx);
            return;
        }
        ui.add_space(7.0);
        for g in state.group_list() {
            chat_row(ui, view, cx, g);
        }
    });
    end_shadows(ui.painter(), list);
}

fn no_chats(ui: &mut Ui, cx: &mut Cx) {
    egui::Frame::new().inner_margin(egui::Margin { left: 16, right: 8, top: 14, bottom: 6 }).show(ui, |ui| {
        ui.label(w::text(t!("The group chats you take part in appear here."), 12.0, hex(0x898989)));
        let link = ui.add(egui::Label::new(w::text(t!("Join by invite link"), 12.0, hex(0x6dcff6))).sense(Sense::click()));
        if hand(link).clicked() {
            cx.groups.open_join_link();
        }
    });
}

/// The picture of a group chat: its own in a circle, or the faces of who is in it.
pub(super) fn chat_picture(ui: &Ui, state: &Steam, g: &ChatGroup, rect: Rect) {
    let edge = hex(0x535c68);
    let round = CornerRadius::same((rect.width() / 2.0) as u8);
    let p = ui.painter();
    if let Some(url) = &g.avatar_url {
        if !w::paint_cover(ui, rect, url, round) {
            p.rect_filled(rect, round, edge);
        }
        return;
    }
    if g.is_saved() {
        p.circle(rect.center(), rect.width() / 2.0 - 1.0, hex(0x2d323b), egui::Stroke::new(2.0, edge));
        let first: String = g.name.chars().take(1).flat_map(char::to_uppercase).collect();
        s::line(p, rect.center(), Align::Center, &first, w::font_medium(rect.width() * 0.47), hex(0xb9c2cc));
        return;
    }
    p.add(egui::Shadow { offset: [1, 1], blur: 8, spread: 0, color: Color32::from_black_alpha(77) }.as_shape(rect, 2));
    p.rect(rect, 2, hex(0x181e25), egui::Stroke::new(2.0, edge), egui::StrokeKind::Inside);
    let inner = rect.shrink(2.0);
    let half = inner.size() / 2.0;
    for (n, id) in g.top_members.iter().take(4).enumerate() {
        let at = Rect::from_min_size(inner.min + vec2(half.x * (n % 2) as f32, half.y * (n / 2) as f32), half);
        if n == 3 && g.top_members.len() > 4 {
            s::line(p, at.center(), Align::Center, &format!("+{}", g.top_members.len() - 3), w::font(8.0), GROUP);
        } else {
            w::paint_cover(ui, at, &art::avatar(state.persona(*id).avatar_hash.as_deref()), SQUARE);
        }
    }
}

/// The height of what stands under a group: the faces of friends in its voice
/// channels, and the channels that are shown.
fn voices_high(state: &Steam, g: &ChatGroup, open: bool) -> f32 {
    let faces = if open || voice::faces(state, g).is_empty() { 0.0 } else { FACES };
    let band = if open && g.voice_channels().next().is_some() { BAND[0] + BAND[1] } else { 0.0 };
    faces + band + voice::under_group(state, g, open).map(|r| voice::channel_high(state, g, r, true)).sum::<f32>()
}

fn chat_row(ui: &mut Ui, view: &mut State, cx: &mut Cx, g: &ChatGroup) {
    let open_voices = view.unfolded.contains(&g.id);
    let faces = if open_voices { Vec::new() } else { voice::faces(cx.state, g) };
    let (whole, _) = ui.allocate_exact_size(vec2(ui.available_width(), CHAT_ROW + if faces.is_empty() { 0.0 } else { FACES }), Sense::hover());
    let has_voice = g.voice_channels().next().is_some();
    // The arrow lies over the row and must not open the chat.
    let all = if has_voice { whole.with_max_x(whole.right() - 28.0) } else { whole };
    let resp = ui.interact(all.shrink2(vec2(0.0, 4.0)), ui.scope_id().with(("chat", g.id)), Sense::click_and_drag());
    let name = cx.state.group_display_name(g);
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, &name));
    follow_keyboard(ui, &resp);
    // A friend who is let go here gets an invitation, after a question.
    if let Some((friend, _, true)) = friend_over(ui, resp.rect, resp.id.with("drop"), |_, _| true) {
        cx.asked.push(Ask::Dialog(Dialog::Invite { friend, group: g.id, room: None }));
    }
    let open = egui::Popup::is_id_open(ui.ctx(), menu::popup_id(resp.id));
    let lit = resp.hovered() || open;
    if lit {
        ui.painter().rect_filled(resp.rect.with_max_x(whole.right()), SQUARE, Color32::from_rgba_unmultiplied(0x2f, 0x38, 0x44, 0x80));
    }
    let y = all.top() + CHAT_ROW / 2.0;
    if !faces.is_empty() {
        voice::paint_faces(ui, pos2(all.left() + 57.0, y + 13.0), all.right() - 4.0, &faces);
    }
    chat_picture(ui, cx.state, g, Rect::from_min_size(pos2(all.left() + 16.0, y - 17.0), Vec2::splat(34.0)));
    let unread = g.unread_count() as usize;
    let words = cut(ui, &name, w::font(14.0), all.width() - 59.0 - if unread > 0 { 40.0 } else { 16.0 });
    let end = s::galley(ui.painter(), pos2(all.left() + 59.0, y), Align::Min, words, if lit { Color32::WHITE } else { GROUP }).right();
    if unread > 0 {
        count(ui.painter(), pos2(all.right() - 16.0, y), unread);
    }
    let arrow = pos2(end + 9.0, y);
    if lit || resp.has_focus() {
        s::arrow_down(ui.painter(), arrow, GROUP);
    }
    s::focus(ui, &resp, resp.rect.shrink(2.0), 0);
    let on_arrow = resp.interact_pointer_pos().is_some_and(|at| (at - arrow).abs().max_elem() < 9.0);
    if resp.clicked() && !on_arrow {
        cx.asked.push(Ask::Chat(ChatTarget::Group(g.id)));
    }
    resp.dnd_set_drag_payload(Dragged::Chat(g.id));
    if resp.dragged() {
        drag_ghost(ui, &name);
    }
    menu::chat(&hand(resp), cx, g, &name);
    if has_voice {
        let at = Rect::from_center_size(pos2(whole.right() - 16.0, y), Vec2::splat(24.0));
        let tip = if open_voices { t!("Less voice channel information") } else { t!("More voice channel information") };
        let resp = spot(ui, &format!("voices-{}", g.id), at, tip);
        let k = over(ui, &resp);
        ui.painter().circle_filled(at.center(), 12.0, hex(0x434953).gamma_multiply(k));
        let rest = if ui.rect_contains_pointer(whole) { hex(0x95a1b8) } else { hex(0x434953) };
        glyphs::paint(ui, at.shrink(6.0), if open_voices { glyphs::FOLD } else { glyphs::UNFOLD }, w::mix(rest, Color32::WHITE, k));
        s::focus(ui, &resp, at, 12);
        follow_keyboard(ui, &resp);
        if s::tip_under(hand(resp), tip).clicked() && !view.unfolded.remove(&g.id) {
            view.unfolded.insert(g.id);
        }
    }
    let state = cx.state;
    // The channels lie on a darker band when all of them show.
    let unfolded = open_voices && has_voice;
    if unfolded {
        let band = Rect::from_min_size(whole.left_bottom(), vec2(whole.width(), voices_high(state, g, true)));
        ui.painter().rect_filled(band, SQUARE, Color32::from_black_alpha(0x22));
        ui.painter().rect_filled(band.with_min_y(band.bottom() - 1.0), SQUARE, hex(0x374752).gamma_multiply(0.5));
        ui.add_space(BAND[0]);
    }
    for room in voice::under_group(state, g, open_voices) {
        for (p, resp) in voice::channel(ui, state, cx.client, g, room, cx.groups, true) {
            let open = egui::Popup::is_id_open(ui.ctx(), menu::popup_id(resp.id));
            view.card.hover(ui, p.steam_id, resp.rect, resp.hovered() && !open, false);
            let mut asks = None;
            menu::person_in_chat(&resp, cx, &p, false, Some((g, &mut asks)), |_, _| {});
            if asks.is_some() {
                cx.groups.modal = asks;
            }
        }
    }
    if unfolded {
        ui.add_space(BAND[1]);
    }
}

/// The question before a group chat is left.
pub(super) fn leave(cx: &mut Cx, g: &ChatGroup, name: &str) {
    cx.groups.modal = Some(GroupModal::ConfirmLeave { group_id: g.id, name: name.to_owned() });
}

// ---------- small helpers ----------

/// Something to click on at `rect`, with its name for screen readers.
pub(super) fn spot(ui: &Ui, id: &str, rect: Rect, name: &str) -> Response {
    let resp = ui.interact(rect, ui.scope_id().with(("steam-friends", id)), Sense::click());
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, name));
    resp
}

/// 0 at rest, 1 under the pointer.
pub(super) fn over(ui: &Ui, resp: &Response) -> f32 {
    ui.ctx().animate_bool_with_time(resp.id.with("over"), resp.hovered(), 0.15)
}

pub(super) fn hand(resp: Response) -> Response {
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// A line of at most `width` points, with three dots where it was cut.
pub(super) fn cut(ui: &Ui, text: &str, font: egui::FontId, width: f32) -> std::sync::Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::simple_singleline(text.to_owned(), font, Color32::PLACEHOLDER);
    job.wrap = egui::text::TextWrapping::truncate_at_width(width.max(0.0));
    ui.painter().layout_job(job)
}

/// The window without a screen, for the tests of these files.
#[cfg(test)]
pub(super) mod bench {
    use super::*;
    use egui::{Event, Key, PointerButton, RawInput};

    pub struct Bench {
        pub egui: egui::Context,
        pub state: Steam,
        pub saved: Saved,
        pub favorites: Vec<SteamId>,
        pub view: State,
        pub asked: Vec<Ask>,
        pub actions: Vec<Action>,
        pub size: Vec2,
        /// What the last frame painted.
        pub shapes: Vec<egui::epaint::ClippedShape>,
        theme: Theme,
        local: LocalState,
        client: Client,
        sent: tokio::sync::mpsc::UnboundedReceiver<Command>,
        time: f64,
    }

    pub fn friend(id: SteamId, name: &str, state: PersonaState, game: Option<AppId>) -> Persona {
        Persona { steam_id: id, name: name.into(), state, game_app_id: game, ..Default::default() }
    }

    impl Bench {
        pub fn new(people: &[Persona]) -> Self {
            let egui = egui::Context::default();
            egui_extras::install_image_loaders(&egui);
            ui::install_fonts(&egui);
            let theme = Theme { widget_style: ui::WidgetStyle::Steam, ..Theme::nevko() };
            theme.apply(&egui);
            let (tx, sent) = tokio::sync::mpsc::unbounded_channel();
            let mut state = Steam { steam_id: 1, persona_name: "Me".into(), link: Link::Online, voice_ready: true, ..Default::default() };
            state.personas.insert(1, friend(1, "Me", PersonaState::Online, None));
            for p in people {
                state.friends.insert(p.steam_id, Relationship::Friend);
                state.personas.insert(p.steam_id, p.clone());
            }
            for (app, name) in [(570, "Dota 2"), (620, "Portal 2"), (730, "Counter-Strike 2")] {
                state.app_names.insert(app, name.into());
            }
            Self {
                egui, state, saved: Saved { hint_read: true, ..Default::default() }, favorites: Vec::new(), view: State::default(), asked: Vec::new(), actions: Vec::new(),
                size: vec2(300.0, 650.0), shapes: Vec::new(), theme, local: LocalState::default(), client: Client::from_sender(tx), sent, time: 0.0,
            }
        }

        /// One frame of `add` with these events. Returns the texts and the filled rectangles.
        pub fn run(&mut self, events: Vec<Event>, add: impl FnOnce(&mut Ui, &mut State, &mut Cx)) -> (Vec<(String, Rect)>, Vec<(Rect, Color32)>) {
            self.time += 0.05;
            let input = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, self.size)), time: Some(self.time), events, ..Default::default() };
            let mut add = Some(add);
            let (mut registry, mut groups) = (Registry::default(), GroupUiState::default());
            let egui = self.egui.clone();
            let mut out = egui.run_ui(input, |ui| {
                let mut cx = Cx {
                    state: &self.state, local: &self.local, client: &self.client, theme: &self.theme, zoom: 1.0, saved: &mut self.saved, favorites: &mut self.favorites,
                    registry: &mut registry, groups: &mut groups, asked: Vec::new(), actions: &mut self.actions,
                };
                if let Some(add) = add.take() {
                    add(ui, &mut self.view, &mut cx);
                }
                self.asked.append(&mut cx.asked);
            });
            out.textures_delta.clear();
            let rects = out.shapes.iter().filter_map(|s| if let egui::Shape::Rect(r) = &s.shape { Some((r.rect, r.fill)) } else { None }).collect();
            self.shapes = out.shapes;
            (settings_window::texts(&self.shapes), rects)
        }

        /// Frames of the whole window.
        pub fn frame(&mut self, events: Vec<Event>) -> (Vec<(String, Rect)>, Vec<(Rect, Color32)>) {
            self.run(events, contents)
        }

        pub fn click(&mut self, at: Pos2, button: PointerButton) -> Vec<(String, Rect)> {
            self.frame(vec![Event::PointerMoved(at)]);
            for pressed in [true, false] {
                self.frame(vec![Event::PointerButton { pos: at, button, pressed, modifiers: Default::default() }]);
            }
            self.frame(vec![]).0
        }

        pub fn key(&mut self, key: Key) {
            self.frame(vec![Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() }]);
        }

        pub fn sent(&mut self) -> Vec<String> {
            std::iter::from_fn(|| self.sent.try_recv().ok()).map(|c| format!("{c:?}")).collect()
        }
    }

    /// Where a text stands.
    pub fn place(texts: &[(String, Rect)], text: &str) -> Rect {
        texts.iter().find(|t| t.0 == text).unwrap_or_else(|| panic!("no {text:?} in {:?}", texts.iter().map(|t| &t.0).collect::<Vec<_>>())).1
    }
}

#[cfg(test)]
mod tests {
    use super::bench::{Bench, friend, place};
    use super::*;
    use PersonaState::{Away, Offline, Online};
    use egui::PointerButton::{Primary, Secondary};

    #[test]
    fn friends_stand_in_the_groups_of_steam() {
        let people = [
            friend(2, "wren", Online, None), friend(3, "Adaeze", Away, None), friend(4, "Moss", Offline, None), friend(5, "Nova", Online, Some(570)),
            friend(6, "Orla", Away, Some(570)), friend(7, "Bas", Online, Some(730)), friend(8, "Ferris", Online, Some(620)), friend(9, "Ilya", Online, None),
        ];
        let mut b = Bench::new(&people);
        b.state.unread.insert(9, 2);
        b.state.friend_categories = vec![model::FriendCategory { id: 1, name: "Raid".into(), members: vec![4, 9] }, model::FriendCategory { id: 2, name: "Empty".into(), members: vec![] }];
        let seen = |b: &Bench| sort_groups(&b.state, &b.saved).iter().map(|g| format!("{}: {}", g.title, g.people.iter().map(|p| p.name.as_str()).collect::<Vec<_>>().join(" "))).collect::<Vec<_>>();
        assert_eq!(seen(&b), [
            "Unread Messages: Ilya", "Dota 2: Nova Orla", "Other Games: Bas Ferris", "Raid: Ilya Moss", "Empty: ", "Online Friends: Ilya wren Adaeze", "Offline: Moss",
        ]);
        // One friend alone in a game: the game is the title. A game without a number has none.
        let mut b = Bench::new(&[friend(5, "Nova", Online, Some(570))]);
        assert_eq!(seen(&b), ["Dota 2: Nova"]);
        b.state.personas.get_mut(&5).unwrap().game_app_id = None;
        b.state.personas.get_mut(&5).unwrap().game_name = Some("Old Arcade".into());
        assert_eq!(seen(&b), ["In Game: Nova"]);
        // Offline friends by the time they were last seen.
        let mut late = [friend(2, "Ada", Offline, None), friend(3, "Zoe", Offline, None)];
        late[1].last_logoff = Some(50);
        let mut b = Bench::new(&late);
        assert_eq!(seen(&b), ["Offline: Ada Zoe"]);
        b.saved.offline_by_time = true;
        assert_eq!(seen(&b), ["Offline: Zoe Ada"]);
        assert_eq!(found(&b.state, "zo").len(), 1);
    }

    #[test]
    fn the_window_has_the_places_of_steam() {
        let mut b = Bench::new(&[friend(2, "Wren", Online, None), friend(3, "Ilya", Online, None), friend(4, "Moss", Offline, None)]);
        b.frame(vec![]);
        let (texts, rects) = b.frame(vec![]);
        let bars: Vec<Rect> = rects.iter().filter(|r| r.1 == BAR).map(|r| r.0).collect();
        assert_eq!((bars[0].top(), bars[0].height(), bars[0].width()), (75.0, 30.0, 300.0));
        let (first, second) = (place(&texts, "Ilya"), place(&texts, "Wren"));
        assert_eq!(second.top() - first.top(), 44.0);
        assert!((56.0..57.0).contains(&second.left()), "{second:?}");
        assert_eq!(place(&texts, "Online Friends").left().round(), 15.0);
        // Offline friends are folded at first, with their number beside the title.
        assert!(texts.iter().all(|t| t.0 != "Moss") && texts.iter().any(|t| t.0 == "(1)"));
        let texts = b.click(place(&texts, "Offline").center(), Primary);
        assert!(texts.iter().any(|t| t.0 == "Moss"));
        // The smallest window and one without room paint without a panic.
        for size in [vec2(226.0, 400.0), vec2(40.0, 30.0)] {
            b.size = size;
            b.frame(vec![]);
        }
    }

    #[test]
    fn a_double_click_or_enter_opens_the_chat() {
        let mut b = Bench::new(&[friend(2, "Wren", Online, None)]);
        b.frame(vec![]);
        let at = place(&b.frame(vec![]).0, "Wren").center();
        b.click(at, Primary);
        assert_eq!(b.asked, []);
        b.click(at, Primary);
        assert_eq!(b.asked, [Ask::Chat(ChatTarget::Friend(2))]);
        b.asked.clear();
        for id in b.egui.interaction_snapshot(|s| s.hovered.iter().copied().collect::<Vec<_>>()) {
            b.egui.memory_mut(|m| m.request_focus(id));
            b.key(egui::Key::Enter);
        }
        assert_eq!(b.asked, [Ask::Chat(ChatTarget::Friend(2))]);
    }

    #[test]
    fn the_menu_of_a_friend_has_the_entries_of_steam_in_their_order() {
        let mut nova = friend(2, "Nova", Online, Some(570));
        nova.server = Some("127.0.0.1:27015".into());
        let mut b = Bench::new(&[nova]);
        b.state.apps = Some([(570, model::OwnedApp { app_id: 570, name: "Dota 2".into(), ..Default::default() })].into());
        b.size = vec2(700.0, 900.0);
        b.frame(vec![]);
        let at = place(&b.frame(vec![]).0, "Nova").center().floor();
        let before = b.frame(vec![]).0.len();
        let texts = b.click(at, Secondary);
        let menu: Vec<&str> = texts[before..].iter().map(|t| t.0.as_str()).collect();
        assert_eq!(menu, ["Send Message", "Start Voice Chat", "View Profile", "Find Games to Play Together", "Trading", "Manage", "Dota 2", "Join Game", "Launch Game", "Watch Game", "Game Info", "Store Page", "Community Hub"]);
        // Rows of 27, and of 26 in the block of the game.
        let top = |text: &str| texts[before..].iter().find(|t| t.0 == text).unwrap().1.top();
        assert_eq!((top("Trading") - top("Find Games to Play Together"), top("Store Page") - top("Game Info")), (27.0, 26.0));
        let at = texts[before..].iter().find(|t| t.0 == "Find Games to Play Together").unwrap().1.center();
        b.click(at, Primary);
        assert!(matches!(&b.actions[..], [Action::Navigate { page, arg: Some(arg) }] if page == "library" && arg == "friend:2"), "{:?}", b.actions.len());
        assert!(b.sent()[0].starts_with("LoadPlayerGames"));
    }

    #[test]
    fn requests_wait_for_confirm() {
        let mut b = Bench::new(&[friend(2, "Dorian", Online, None), friend(3, "Pere", Online, None), friend(4, "Zed", Online, None)]);
        b.state.friends = [(2, Relationship::RequestRecipient), (3, Relationship::RequestRecipient), (4, Relationship::RequestInitiator)].into();
        b.view.requests = true;
        b.frame(vec![]);
        let (texts, _) = b.frame(vec![]);
        assert!(["Dorian", "Pere", "Zed", "Invitations Sent"].iter().all(|t| texts.iter().any(|x| x.0 == *t)));
        let row = |name: &str| place(&texts, name).center().y + 5.0;
        // Ignore the first one and block them, accept the second.
        b.click(pos2(300.0 - 14.0 - 20.0, row("Dorian")), Primary);
        b.click(pos2(40.0, row("Dorian")), Primary);
        b.click(pos2(300.0 - 14.0 - 52.0, row("Pere")), Primary);
        assert_eq!(b.sent(), Vec::<String>::new(), "nothing goes out before the answer is confirmed");
        b.click(place(&texts, "Confirm").center(), Primary);
        assert_eq!(b.sent(), ["RemoveFriend { steam_id: 2 }", "AddFriend { steam_id: 3 }", "BlockFriend { steam_id: 2, block: true }"]);
    }

    #[test]
    fn a_group_that_invites_stands_over_the_requests_and_is_answered_once() {
        let group = 103582791429521777;
        let mut b = Bench::new(&[friend(2, "Dorian", Online, None)]);
        b.state.friends = [(2, Relationship::RequestRecipient)].into();
        b.state.clans = [(group, ClanRelationship::Invited), (group + 1, ClanRelationship::Member)].into();
        b.state.personas.insert(group, Persona { steam_id: group, name: "Night Owls".into(), ..Default::default() });
        b.state.clan_counts.insert(group, (40, 7, 0));
        // It counts with the requests, and is no friend in the list.
        b.frame(vec![]);
        let (texts, _) = b.frame(vec![]);
        assert!(has(&texts, "2") && !has(&texts, "Night Owls"));
        b.view.requests = true;
        b.frame(vec![]);
        let (texts, _) = b.frame(vec![]);
        assert!(["Incoming Steam Group Invites", "40 MEMBERS", "7", "Dorian"].iter().all(|t| has(&texts, t)), "{texts:?}");
        assert!(place(&texts, "Night Owls").top() < place(&texts, "Dorian").top());
        let accept = place(&texts, "Accept").center();
        b.click(accept, Primary);
        b.click(accept, Primary);
        b.click(place(&texts, "Decline").center(), Primary);
        assert_eq!(b.sent(), [format!("Hub(AnswerGroupInvite {{ group: {group}, accept: true }})")]);
        b.click(place(&texts, "Night Owls").center(), Primary);
        assert!(matches!(&b.actions[..], [Action::Navigate { page, arg: Some(arg) }] if page == "group" && *arg == group.to_string()));
        b.state.clans.insert(group, ClanRelationship::Member);
        assert!(!has(&b.frame(vec![]).0, "Night Owls"));
    }

    #[test]
    fn a_second_click_does_not_answer_the_group_that_moved_up() {
        let (first, second) = (103582791429521871, 103582791429521872);
        let mut b = Bench::new(&[]);
        let invited = |list: &[u64]| client::Event::Clans(list.iter().map(|id| (*id, ClanRelationship::Invited)).collect());
        b.state.apply(&invited(&[first, second]));
        // The name of the first one has not come.
        b.state.personas.insert(second, Persona { steam_id: second, name: "Bakers".into(), ..Default::default() });
        b.state.clans_changed = None;
        b.view.requests = true;
        b.frame(vec![]);
        let (texts, _) = b.frame(vec![]);
        assert!(has(&texts, "2") && place(&texts, "Steam group").top() < place(&texts, "Bakers").top());
        let accept = place(&texts, "Accept").center();
        b.click(accept, Primary);
        b.state.apply(&invited(&[second]));
        b.click(accept, Primary);
        assert_eq!(b.sent(), [format!("Hub(AnswerGroupInvite {{ group: {first}, accept: true }})")]);
        b.state.clans_changed = None;
        b.click(accept, Primary);
        assert_eq!(b.sent(), [format!("Hub(AnswerGroupInvite {{ group: {second}, accept: true }})")]);
    }

    #[test]
    fn without_the_friends_network_the_window_offers_to_sign_in() {
        let mut b = Bench::new(&[friend(2, "Wren", Online, None)]);
        b.state.personas.get_mut(&1).unwrap().state = Offline;
        b.frame(vec![]);
        let (texts, _) = b.frame(vec![]);
        assert!(texts.iter().all(|t| t.0 != "Wren"));
        b.click(place(&texts, "SIGN IN").center(), Primary);
        assert_eq!(b.sent(), ["SetPersonaState(Online)"]);
        b.state.link = Link::Offline;
        b.click(place(&texts, "SIGN IN").center(), Primary);
        assert_eq!(b.sent().len(), 1);
    }

    fn has(texts: &[(String, Rect)], text: &str) -> bool {
        texts.iter().any(|t| t.0 == text)
    }

    #[test]
    fn who_is_away_comes_after_the_others_in_the_same_game() {
        let mut b = Bench::new(&[friend(2, "Zoe", Online, Some(570)), friend(3, "Ada", Away, Some(570)), friend(4, "Bas", Offline, None)]);
        b.state.friend_categories = vec![model::FriendCategory { id: 1, name: "All".into(), members: vec![2, 3, 4] }];
        let seen: Vec<String> = sort_groups(&b.state, &b.saved).iter().map(|g| g.people.iter().map(|p| p.name.as_str()).collect::<Vec<_>>().join(" ")).collect();
        assert_eq!(seen, ["Zoe Ada", "Zoe Ada Bas", "Bas"]);
    }

    #[test]
    fn a_message_from_a_stranger_stands_with_the_unread_ones() {
        let mut b = Bench::new(&[friend(2, "Wren", Online, None)]);
        b.state.friends.insert(8, Relationship::Blocked);
        b.state.personas.insert(9, friend(9, "Stranger", Online, None));
        for (id, time) in [(2, 30), (9, 20), (8, 10), (7, 25)] {
            b.state.apply(&client::Event::Message(model::ChatMessage::new(id, id, "hi", (time, 0))));
        }
        let unread = |b: &Bench| sort_groups(&b.state, &b.saved)[0].people.iter().map(|p| p.steam_id).collect::<Vec<_>>();
        // The oldest message first. Who 7 is has not come from Steam yet; 8 is blocked.
        assert_eq!(unread(&b), [9, 7, 2]);
        b.frame(vec![]);
        let at = place(&b.frame(vec![]).0, "Stranger").center();
        b.click(at, Primary);
        b.click(at, Primary);
        assert_eq!(b.asked, [Ask::Chat(ChatTarget::Friend(9))]);
    }

    #[test]
    fn a_list_without_friends_says_so() {
        let mut b = Bench::new(&[]);
        b.frame(vec![]);
        assert!(has(&b.frame(vec![]).0, "Friends Network Loading..."));
        b.state.friends_loaded = true;
        let (texts, _) = b.frame(vec![]);
        assert!(has(&texts, "You have no friends on Steam yet.") && !has(&texts, "Friends Network Loading..."));
    }

    #[test]
    fn a_letter_begins_the_search_and_enter_opens_the_first_chat() {
        let mut b = Bench::new(&[friend(2, "Wren", Online, None), friend(3, "Wrath", Away, None), friend(4, "Zoe", Online, None)]);
        b.frame(vec![]);
        b.frame(vec![egui::Event::Text(" ".into())]);
        assert_eq!(b.view.search, None, "a space is a click");
        for letter in ["w", "r"] {
            b.frame(vec![egui::Event::Text(letter.into())]);
            b.frame(vec![]);
        }
        assert_eq!(b.view.search.as_deref(), Some("wr"));
        let (texts, _) = b.frame(vec![]);
        assert!(has(&texts, "Wrath") && !has(&texts, "Zoe"));
        b.key(egui::Key::Enter);
        assert_eq!((&b.asked[..], b.view.search.as_deref()), (&[Ask::Chat(ChatTarget::Friend(2))][..], Some("")));
        // The field stays, and Escape puts it away.
        b.frame(vec![]);
        b.frame(vec![egui::Event::Text("z".into())]);
        assert_eq!(b.view.search.as_deref(), Some("z"));
        b.key(egui::Key::Enter);
        assert_eq!(b.asked.last(), Some(&Ask::Chat(ChatTarget::Friend(4))));
        b.frame(vec![]);
        b.key(egui::Key::Escape);
        assert_eq!(b.view.search, None);
    }

    #[test]
    fn the_menu_of_a_friend_stays_when_they_start_a_game() {
        let mut b = Bench::new(&[friend(2, "Wren", Online, None), friend(3, "Zoe", Online, None)]);
        b.size = vec2(700.0, 900.0);
        b.frame(vec![]);
        let at = place(&b.frame(vec![]).0, "Wren").center();
        assert!(has(&b.click(at, Secondary), "Send Message"));
        b.state.personas.get_mut(&2).unwrap().game_app_id = Some(570);
        for _ in 0..3 {
            b.frame(vec![]);
        }
        let (texts, _) = b.frame(vec![]);
        assert!(has(&texts, "Send Message") && texts.iter().filter(|t| t.0 == "Dota 2").count() == 3, "the group, the row and the menu name it: {texts:?}");
        // Offline friends are folded: there is no row at all then.
        *b.state.personas.get_mut(&2).unwrap() = friend(2, "Wren", Offline, None);
        b.frame(vec![]);
        let texts = b.frame(vec![]).0;
        b.click(place(&texts, "Send Message").center(), Primary);
        assert_eq!(b.asked, [Ask::Chat(ChatTarget::Friend(2))]);
        assert!(!has(&b.frame(vec![]).0, "Send Message"));
        // A click somewhere else closes it too, and another row has its own.
        let at = place(&b.frame(vec![]).0, "Zoe").center();
        assert!(has(&b.click(at, Secondary), "Send Message"));
        assert!(!has(&b.click(pos2(600.0, 500.0), Primary), "Send Message"));
    }

    #[test]
    fn a_menu_without_room_beside_it_unfolds_its_entries() {
        for (wide, folds) in [(300.0, true), (1000.0, false)] {
            let mut b = Bench::new(&[friend(2, "Nova", Online, None)]);
            b.size = vec2(wide, 650.0);
            b.frame(vec![]);
            let at = place(&b.frame(vec![]).0, "Nova").center();
            let texts = b.click(at, Secondary);
            let (from, to) = (place(&texts, "Send Message").center(), place(&texts, "Manage").center());
            for step in 0..=20 {
                b.frame(vec![egui::Event::PointerMoved(from + (to - from) * step as f32 / 20.0)]);
            }
            for _ in 0..10 {
                b.frame(vec![]);
            }
            assert_eq!(has(&b.frame(vec![]).0, "Add Nickname"), !folds, "only a menu beside this one opens by itself, at {wide}");
            let texts = b.click(to, Primary);
            assert!(!has(&texts, "View Inventory"), "at {wide}");
            for _ in 0..2 {
                b.frame(vec![]);
            }
            let (texts, _) = b.frame(vec![]);
            let entry = place(&texts, "Add Nickname");
            assert!(entry.right() <= wide && has(&texts, "Send Message"), "at {wide}: {entry:?}");
            b.click(entry.center(), Primary);
            assert!(matches!(b.asked[..], [Ask::Dialog(Dialog::Nickname { id: 2, .. })]), "at {wide}: {:?}", b.asked);
            assert!(!has(&b.frame(vec![]).0, "Send Message"), "at {wide}");
        }
    }

    #[test]
    fn the_tab_key_reaches_the_rows_below() {
        let people: Vec<Persona> = (0..40).map(|i| friend(10 + i, &format!("F{i:02}"), Online, None)).collect();
        let mut b = Bench::new(&people);
        b.frame(vec![]);
        for _ in 0..44 {
            b.key(egui::Key::Tab);
            b.frame(vec![]);
        }
        for _ in 0..20 {
            b.frame(vec![]);
        }
        let texts = b.frame(vec![]).0;
        assert!(has(&texts, "F30") && !has(&texts, "F00"), "{texts:?}");
    }

    /// Pulls what is at `from` to the place that `to` finds, and lets it go.
    fn pull(b: &mut Bench, from: Pos2, to: impl Fn(&[(String, Rect)]) -> Pos2) {
        let button = |pos, pressed| egui::Event::PointerButton { pos, button: Primary, pressed, modifiers: Default::default() };
        b.frame(vec![egui::Event::PointerMoved(from)]);
        b.frame(vec![button(from, true)]);
        // The place for the favorites comes up and moves the list down.
        b.frame(vec![egui::Event::PointerMoved(from + vec2(10.0, 0.0))]);
        b.frame(vec![]);
        let to = to(&b.frame(vec![]).0);
        for step in 1..=5 {
            b.frame(vec![egui::Event::PointerMoved(from + (to - from) * step as f32 / 5.0)]);
        }
        b.frame(vec![]);
        b.frame(vec![button(to, false)]);
        b.frame(vec![]);
    }

    #[test]
    fn a_friend_can_be_pulled_onto_a_category_a_group_chat_and_the_favorites() {
        let mut b = Bench::new(&[friend(2, "Wren", Online, None), friend(3, "Zoe", Online, None), friend(4, "Ada", Online, None)]);
        b.size = vec2(300.0, 900.0);
        b.state.friend_categories = vec![model::FriendCategory { id: 1, name: "Raid".into(), members: vec![2] }, model::FriendCategory { id: 2, name: "Chess".into(), members: vec![] }];
        b.state.chat_groups.insert(7, ChatGroup { id: 7, name: "Squad".into(), ..Default::default() });
        b.frame(vec![]);
        let texts = b.frame(vec![]).0;
        let at = |text: &str| place(&texts, text).center();
        let over = |text: &'static str| move |texts: &[(String, Rect)]| place(texts, text).center();
        pull(&mut b, at("Zoe"), over("Raid"));
        assert_eq!(b.sent(), ["EditFriendCategory { id: 1, name: \"Raid\", add: [3], remove: [] }"]);
        // Out of one category onto another, and out of all of them. The first Wren is the one in "Raid".
        pull(&mut b, at("Wren"), over("Chess"));
        assert_eq!(b.sent(), ["EditFriendCategory { id: 2, name: \"Chess\", add: [2], remove: [] }", "EditFriendCategory { id: 1, name: \"Raid\", add: [], remove: [2] }"]);
        pull(&mut b, at("Wren"), over("Online Friends"));
        assert_eq!(b.sent(), ["EditFriendCategory { id: 1, name: \"Raid\", add: [], remove: [2] }"]);
        pull(&mut b, at("Zoe"), over("Online Friends"));
        assert_eq!(b.sent(), Vec::<String>::new(), "it was there already");
        pull(&mut b, at("Zoe"), over("Squad"));
        assert_eq!(b.asked, [Ask::Dialog(Dialog::Invite { friend: 3, group: 7, room: None })]);
        // Favorites change places: Ada from the third place to the first.
        b.favorites = vec![2, 3, 4];
        b.frame(vec![]);
        b.frame(vec![]);
        pull(&mut b, pos2(139.0, 130.0), |_| pos2(10.0, 130.0));
        assert_eq!(b.favorites, [4, 2, 3]);
        pull(&mut b, pos2(31.0, 130.0), |_| pos2(290.0, 130.0));
        assert_eq!(b.favorites, [2, 3, 4]);
        pull(&mut b, pos2(31.0, 130.0), |_| pos2(90.0, 130.0));
        assert_eq!(b.favorites, [3, 2, 4]);
    }

    #[test]
    fn saved_places_survive_an_older_file() {
        let saved: Saved = serde_json::from_str(r#"{"chats_folded":true}"#).unwrap();
        assert_eq!(saved, Saved { chats_folded: true, ..Default::default() });
        assert!(saved.folded.contains("offline"));
    }
}
