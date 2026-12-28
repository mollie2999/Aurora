//! The menus of the friends list and of the chats. Steam draws them unlike its
//! other menus: rows of 27 with a line between them, and a dark block for a game.

use super::friends::{Ask, Cx, game_icon};
use super::friends_dialogs::Dialog;
use super::{glyphs, voice};
use crate::builtin::community::{Sender, accept_invite};
use crate::builtin::group_chat::{ChatTarget, GroupModal};
use client::Command;
use egui::containers::menu::{MenuConfig, SubMenu, menu_style};
use egui::{Align, Color32, CornerRadius, Id, Layout, Popup, PopupAnchor, PopupCloseBehavior, PopupKind, Pos2, Rect, Response, Role, Sense, SetOpenCommand, Shape, Stroke, Style, Ui, Vec2, WidgetInfo, pos2, vec2};
use extensions::{Action, Env};
use i18n::t;
use model::{AppId, ChatGroup, ChatRight, GroupChange, Persona, PersonaState, Relationship, SteamId};
use ui::steam_style::{self as s, hex};
use ui::widgets as w;

const FILL: Color32 = hex(0x3c4047);
const WORDS: Color32 = hex(0x9ca4a7);
const LIT_WORDS: Color32 = hex(0xb8c5c9);
const LIT: Color32 = hex(0x5a6069);
/// Help under an entry.
const HELP: Color32 = hex(0x707379);
/// Space between the edge of a menu and its rows.
const PAD: f32 = 4.0;
/// The room that a menu beside another one needs: the longest entry, "Block All
/// Communication", takes up to 260 points in the languages of Aurora.
const BESIDE: f32 = 270.0;

/// The group whose title was clicked.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Of {
    Game(AppId),
    Category(i32),
    Other,
}

/// The menu of the thing with this id.
pub(super) fn popup_id(id: Id) -> Id {
    id.with("popup")
}

fn style(style: &mut Style) {
    menu_style(style);
    style.visuals.window_fill = FILL;
}

/// The rows of a menu as they are added.
pub(super) struct Rows<'u> {
    ui: &'u mut Ui,
    /// The line over the next row: none over the first one.
    line: Option<Color32>,
    /// How far the words are moved in, under an entry that is unfolded.
    inset: f32,
}

#[derive(Default, Clone, Copy)]
struct Row<'a> {
    help: &'a str,
    /// The note goes on under itself: it is long, and must not stretch the menu.
    folded: bool,
    /// Where the words begin.
    left: f32,
    /// 26 high instead of 27, without a line over it.
    flat: bool,
    /// In the dark block of a game.
    dark: bool,
    /// Play, in front of the words.
    play: bool,
    sub: bool,
    /// Its entries stand under it, or will on a click.
    folds: Option<bool>,
    /// The state one is in.
    on: bool,
    tick: Option<bool>,
}

/// Paints the ground of a menu behind what `add` puts in it.
fn filled<R>(ui: &mut Ui, add: impl FnOnce(&mut Rows) -> R) -> R {
    let ground = ui.painter().add(Shape::Noop);
    ui.spacing_mut().item_spacing = Vec2::ZERO;
    let out = add(&mut Rows { ui, line: None, inset: 0.0 });
    let rect = ui.min_rect().expand(PAD);
    let reach = vec2(rect.width() / 2.0, rect.height()) * std::f32::consts::SQRT_2;
    let light = |p: Pos2| w::mix(FILL, hex(0x33363d), ((p - rect.center_top()) / reach).length() * 2.0 - 1.0);
    ui.painter().set(ground, Shape::mesh(s::shaded(rect, 8, 12, 0.0, light)));
    out
}

/// The look of a menu, and what closes it: an entry that was picked does that
/// itself, so a click that unfolds something leaves the menu open.
fn dressed(menu: Popup) -> Popup {
    menu.style(style as fn(&mut Style)).close_behavior(PopupCloseBehavior::CloseOnClickOutside)
}

/// Something else than entries on the ground of a menu, over `button` or under it.
pub(super) fn board<R>(button: &Response, align: egui::RectAlign, add: impl FnOnce(&mut Ui) -> R) -> Option<R> {
    let shown = dressed(Popup::menu(button)).id(popup_id(button.id)).align(align).show(|ui| filled(ui, |rows| rows.place(add)));
    shown.map(|shown| shown.inner)
}

/// The menu of a click with the right button on `resp`.
fn context(resp: &Response, add: impl FnOnce(&mut Rows)) {
    dressed(Popup::context_menu(resp)).id(popup_id(resp.id)).show(|ui| filled(ui, add));
}

impl Rows<'_> {
    pub fn ui(&self) -> &Ui {
        self.ui
    }

    /// Something that is no entry.
    pub fn place<R>(&mut self, add: impl FnOnce(&mut Ui) -> R) -> R {
        add(self.ui)
    }

    fn row(&mut self, label: &str, look: Row) -> Response {
        let ui = &mut *self.ui;
        let left = self.inset + if look.left > 0.0 { look.left } else { 6.0 };
        let right = if look.sub || look.folds.is_some() { 26.0 } else { 4.5 };
        // Steam opens a menu as a window. Here it has to fit in this one.
        let most = ui.ctx().content_rect().width() - 2.0 * PAD;
        let words = |text: &str, size: f32, wide: f32, rows: usize| {
            let mut job = egui::text::LayoutJob::simple(text.to_owned(), w::font(size), Color32::PLACEHOLDER, (most - left - right).min(wide).max(60.0));
            job.wrap.max_rows = rows;
            job.wrap.overflow_character = Some('…');
            ui.painter().layout_job(job)
        };
        let text = words(label, 14.0, f32::INFINITY, 2);
        let (note, rows) = if look.folded { (340.0, 4) } else { (f32::INFINITY, 2) };
        let help = (!look.help.is_empty()).then(|| words(look.help, 11.0, note, rows));
        let more = (text.rows.len() - 1) as f32 * 17.0 + help.as_ref().map_or(0.0, |h| h.rows.len() as f32 * 14.0) + if look.tick.is_some() { 3.0 } else { 0.0 };
        let top = if look.flat { 0.0 } else { 1.0 };
        let wide = text.size().x.max(help.as_ref().map_or(0.0, |h| h.size().x)).ceil() + left + right;
        let wide = if ui.is_sizing_pass() { wide } else { ui.available_width().max(wide.min(most)) };
        let (rect, resp) = ui.allocate_exact_size(vec2(wide, top + 26.0 + more), Sense::click());
        let enabled = ui.is_enabled();
        resp.widget_info(|| match look.tick {
            Some(on) => WidgetInfo::selected(Role::MenuItemCheckBox, enabled, on, label),
            None if look.on => WidgetInfo::selected(Role::MenuItem, enabled, true, label),
            None => WidgetInfo::labeled(Role::MenuItem, enabled, label),
        });
        let line = self.line.replace(hex(0x464c52));
        if !ui.is_rect_visible(rect) {
            return resp;
        }
        let open = look.sub && egui::containers::menu::MenuState::from_ui(ui, |state, _| state.open_item == Some(SubMenu::id_from_widget_id(resp.id)));
        let lit = enabled && (resp.hovered() || resp.has_focus() || open);
        let p = ui.painter();
        if look.dark {
            p.rect_filled(rect, CornerRadius::ZERO, Color32::from_black_alpha(102));
        }
        if let Some(color) = line.filter(|_| top > 0.0) {
            p.rect_filled(rect.with_max_y(rect.top() + 1.0), CornerRadius::ZERO, color);
        }
        if lit {
            p.rect_filled(rect.with_min_y(rect.top() + top), CornerRadius::ZERO, LIT);
        }
        let color = if look.on { hex(0x6dcff6) } else if !enabled { s::TEXT_DEAD } else if lit { LIT_WORDS } else { WORDS };
        let y = rect.top() + top + 13.0;
        let at = s::galley(p, pos2(rect.left() + left, y), Align::Min, text, color);
        if let Some(help) = help {
            p.galley(pos2(rect.left() + left, at.bottom() - if look.tick.is_some() { 1.0 } else { 2.0 }), help, if lit { hex(0x93969c) } else { HELP });
        }
        if look.play {
            let c = pos2(rect.left() + 16.0, y);
            let color = if lit { hex(0xd0d9e9) } else { hex(0x8b97ac) };
            p.circle_stroke(c, 9.5, Stroke::new(1.0, color));
            s::play_glyph(p, Rect::from_center_size(c + vec2(0.5, 0.0), Vec2::splat(7.0)), color);
        }
        if let Some(on) = look.tick {
            let square = Rect::from_center_size(pos2(rect.left() + 14.0, y), Vec2::splat(14.0));
            p.rect_filled(square, 2, hex(0x282b30));
            if on {
                glyphs::paint(ui, square.shrink(2.0), glyphs::DONE, hex(0x1a9fff));
            }
        }
        let arrow = pos2(rect.right() - 13.5, y);
        if look.folds == Some(true) {
            s::arrow_down(ui.painter(), arrow, color);
        } else if look.sub || look.folds.is_some() {
            s::arrow_right(ui.painter(), arrow, color);
        }
        resp.on_hover_cursor(egui::CursorIcon::PointingHand)
    }

    /// An entry. True when it was picked, which closes the menu.
    pub fn item(&mut self, label: &str) -> bool {
        self.pick(label, Row::default())
    }

    /// An entry with a note under it. One that is not `on` only shows the note.
    pub fn explained(&mut self, label: &str, help: &str, on: bool) -> bool {
        if on {
            return self.pick(label, Row { help, folded: true, ..Row::default() });
        }
        self.off(label, Row { help, folded: true, ..Row::default() });
        false
    }

    fn pick(&mut self, label: &str, look: Row) -> bool {
        let picked = self.row(label, look).clicked();
        if picked {
            self.ui.close();
        }
        picked
    }

    /// The next entry begins another group.
    pub fn group(&mut self) {
        if self.line.is_some() {
            self.line = Some(hex(0x696969));
        }
    }

    /// An entry with more entries, in a menu beside this one. Steam opens that
    /// as a window. Where ours has no room, it would cover this menu, so there
    /// a click unfolds the entries under their title.
    pub fn submenu(&mut self, label: &str, add: impl FnOnce(&mut Rows)) {
        let (left, screen) = (self.ui.min_rect().left(), self.ui.ctx().content_rect());
        let right = left + self.ui.available_width();
        if (left - screen.left()).max(screen.right() - right) < BESIDE {
            return self.unfolded(label, add);
        }
        let entry = self.row(label, Row { sub: true, ..Row::default() });
        // It starts level with its entry, over the edge of this menu.
        let margin = std::mem::take(&mut self.ui.spacing_mut().menu_margin);
        let config = MenuConfig::find(self.ui).submenu_gap(1.0).style(|st: &mut Style| {
            style(st);
            st.spacing.menu_margin = egui::Margin::same(PAD as i8);
        });
        SubMenu::new().config(config).show(self.ui, &entry, |ui| filled(ui, add));
        self.ui.spacing_mut().menu_margin = margin;
    }

    fn unfolded(&mut self, label: &str, add: impl FnOnce(&mut Rows)) {
        let key = self.ui.scope_id().with(("unfolded", label));
        let now = self.ui.ctx().cumulative_pass_nr();
        // It folds again with the menu: open is what was drawn in the last pass.
        let mut open = self.ui.data(|d| d.get_temp::<u64>(key)).is_some_and(|last| last + 1 >= now);
        open ^= self.row(label, Row { folds: Some(open), ..Row::default() }).clicked();
        if !open {
            self.ui.data_mut(|d| d.remove::<u64>(key));
        } else {
            self.ui.data_mut(|d| d.insert_temp(key, now));
            self.inset += 14.0;
            add(self);
            self.inset -= 14.0;
        }
    }

    /// The title of the dark block about a game.
    fn game(&mut self, state: &client::State, app: Option<AppId>, name: &str) {
        let ui = &mut *self.ui;
        let most = ui.ctx().content_rect().width() - 2.0 * PAD;
        let words = super::friends::cut(ui, name, w::font(14.0), (most - 40.0).min(170.0));
        let wide = words.size().x.ceil() + 40.0;
        let wide = if ui.is_sizing_pass() { wide } else { ui.available_width() };
        let (rect, _) = ui.allocate_exact_size(vec2(wide, 31.0), Sense::hover());
        ui.painter().rect_filled(rect.with_min_y(rect.top() + 1.0), CornerRadius::ZERO, Color32::from_black_alpha(102));
        let y = rect.top() + 15.5;
        if let Some(app) = app {
            game_icon(ui, state, app, Rect::from_center_size(pos2(rect.left() + 16.0, y), Vec2::splat(20.0)), 2);
        }
        s::galley(ui.painter(), pos2(rect.left() + 32.0, y), Align::Min, words, hex(0xcbdde4));
        self.line = None;
    }

    /// An entry of that block.
    fn play(&mut self, label: &str, play: bool) -> bool {
        self.pick(label, Row { left: 32.0, flat: true, dark: true, play, ..Row::default() })
    }
}

// ---------- one's own menu ----------

/// The menu of one's own name: the states, "Do Not Disturb", the name.
pub(super) fn own(button: &Response, cx: &mut Cx, me: &Persona, at: Pos2) {
    let anchor = Rect::from_min_size(pos2(at.x, at.y), Vec2::ZERO);
    let menu = dressed(Popup::menu(button)).id(popup_id(button.id)).anchor(anchor);
    let menu = if button.secondary_clicked() { menu.open_memory(Some(SetOpenCommand::Bool(true))) } else { menu };
    menu.show(|ui| {
        filled(ui, |rows| {
            rows.ui.add_space(1.0);
            let states = [
                (PersonaState::Online, t!("Online"), ""),
                (PersonaState::Away, t!("Away|steam"), ""),
                (PersonaState::Invisible, t!("Invisible"), t!("You look offline, but chat still works")),
                (PersonaState::Offline, t!("Offline"), t!("Sign out of Friends & Chat")),
            ];
            for (state, label, help) in states {
                if rows.pick(label, Row { help, flat: true, on: me.state == state, ..Row::default() }) {
                    cx.client.send(Command::SetPersonaState(state));
                }
            }
            let quiet = cx.saved.do_not_disturb;
            if rows.pick(t!("Do Not Disturb"), Row { help: t!("Disables all chat notifications"), left: 26.0, tick: Some(quiet), ..Row::default() }) {
                cx.saved.do_not_disturb = !quiet;
            }
            if rows.item(t!("Edit Profile Name")) {
                cx.go("profile", "edit".into());
            }
        });
    });
}

// ---------- a friend ----------

/// The menu of a friend that is open. The list keeps it and not the row where
/// it was opened, which goes away when the friend starts a game.
pub(super) struct OfFriend {
    id: SteamId,
    /// The row or the favorite where it was opened.
    row: Id,
    at: PopupAnchor,
    /// It opens in this frame.
    opens: bool,
}

/// Opens the menu of a friend, or of somebody who asks to be one or was asked,
/// on a click of the right button on `resp`. `ask` opens it without that.
pub(super) fn friend(resp: &Response, menu: &mut Option<OfFriend>, id: SteamId, ask: bool) {
    if resp.secondary_clicked() || ask {
        // From the keyboard there is no place where the pointer clicked.
        let at = if resp.interact_pointer_pos().is_some() { PopupAnchor::PointerFixed } else { resp.into() };
        *menu = Some(OfFriend { id, row: resp.id, at, opens: true });
    }
}

/// Shows the menu that [`friend`] opened.
pub(super) fn show(ui: &Ui, menu: &mut Option<OfFriend>, cx: &mut Cx) {
    let Some(of) = menu else { return };
    let p = cx.state.persona(of.id);
    let opens = std::mem::take(&mut of.opens).then_some(SetOpenCommand::Bool(true));
    let popup = Popup::new(popup_id(of.row), ui.ctx().clone(), of.at, ui.layer_id())
        .kind(PopupKind::Menu)
        .layout(Layout::top_down_justified(Align::Min))
        .anchor_widget(of.row)
        .open_memory(opens);
    if dressed(popup).show(|ui| filled(ui, |rows| person_rows(rows, cx, &p, false, None))).is_none() {
        *menu = None;
    }
}

/// The entries about a person. `in_chat`: from the tab or a message, where
/// "Send Message" would lead to the place where one already is.
/// `group`: the chat with a group where they were seen, see [`moderation`].
pub(super) fn person_rows(rows: &mut Rows, cx: &mut Cx, p: &Persona, in_chat: bool, group: Option<(&ChatGroup, &mut Option<GroupModal>)>) {
    let id = p.steam_id;
    let relation = cx.state.friends.get(&id).copied().unwrap_or(Relationship::None);
    let friend = relation == Relationship::Friend;
    let blocked = matches!(relation, Relationship::Blocked | Relationship::Ignored);
    let asks = relation == Relationship::RequestRecipient;
    let asked = relation == Relationship::RequestInitiator;
    if id == cx.state.steam_id {
        if rows.item(t!("View Profile")) {
            cx.go("profile", id.to_string());
        }
        if let Some((g, asks)) = group {
            moderation(rows, cx.client, g, model::steam_id_to_account(id), p, asks);
        }
        return;
    }
    if !in_chat && !asks && !asked && !blocked && rows.item(t!("Send Message")) {
        cx.asked.push(Ask::Chat(ChatTarget::Friend(id)));
    }
    voice::entries(rows, cx, p, in_chat);
    rows.group();
    if rows.item(t!("View Profile")) {
        cx.go("profile", id.to_string());
    }
    if rows.item(t!("Find Games to Play Together")) {
        cx.client.send(Command::LoadPlayerGames { steam_id: id, language: i18n::language().steam_name().into() });
        cx.go("library", format!("friend:{id}"));
    }
    // The last thing they said, as Steam's client takes it.
    let said = cx.state.chats.get(&id).filter(|_| in_chat).and_then(|chat| chat.iter().rev().find(|m| m.from == id));
    if let Some(said) = said && rows.item(t!("Report|steam")) {
        super::chat_report::ask(rows.ui().ctx(), cx.state.steam_id, client::ChatRecipient::Friend(id), id, (said.time as u32, said.ordinal));
    }
    if let Some((g, asks)) = group {
        moderation(rows, cx.client, g, model::steam_id_to_account(cx.state.steam_id), p, asks);
    }
    if friend {
        rows.submenu(t!("Trading|steam"), |rows| {
            if rows.item(t!("View Inventory")) {
                cx.go("inventory", id.to_string());
            }
            if rows.item(t!("Send a Trade Offer")) {
                crate::links::open_http(&format!("https://steamcommunity.com/tradeoffer/new/?partner={}", model::steam_id_to_account(id)));
            }
        });
        rows.submenu(t!("Manage|steam"), |rows| manage(rows, cx, p));
    } else {
        if asks {
            if rows.item(t!("Accept Friend Request")) {
                cx.client.send(Command::AddFriend { steam_id: id });
            }
            if rows.item(t!("Ignore Friend Request")) {
                cx.client.send(Command::RemoveFriend { steam_id: id });
            }
            names(rows, cx, id);
        } else if asked {
            if rows.item(t!("Cancel Invitation")) {
                cx.asked.push(Ask::Dialog(Dialog::Remove(id)));
            }
        } else if !blocked && rows.item(t!("Add Friend")) {
            cx.client.send(Command::AddFriend { steam_id: id });
            cx.actions.push(Action::Toast(t!("Invitation sent. This person joins your friends list as soon as they accept.").into()));
        }
        if asks || asked {
            nickname(rows, cx, p);
        }
        block(rows, cx, id, blocked);
    }
    let env = Env { state: cx.state, local: cx.local, theme: cx.theme, zoom: cx.zoom, client: cx.client, actions: &mut *cx.actions };
    let top = rows.ui.cursor().top();
    cx.registry.friend_menu(p, rows.ui, env);
    // Plugins add plain buttons, which do not close the menu by themselves.
    let theirs = rows.ui.min_rect().with_min_y(top);
    if theirs.height() > 0.0 && rows.ui.rect_contains_pointer(theirs) && rows.ui.input(|i| i.pointer.any_click()) {
        rows.ui.close();
    }
    games(rows, cx, p);
}

fn nickname(rows: &mut Rows, cx: &mut Cx, p: &Persona) {
    let has = p.nickname.as_ref().is_some_and(|n| !n.is_empty());
    if rows.item(if has { t!("Change Nickname") } else { t!("Add Nickname") }) {
        cx.asked.push(Ask::Dialog(Dialog::Nickname { id: p.steam_id, text: p.nickname.clone().unwrap_or_default() }));
    }
}

fn block(rows: &mut Rows, cx: &mut Cx, id: SteamId, blocked: bool) {
    if rows.item(if blocked { t!("Unblock All Communication") } else { t!("Block All Communication") }) {
        cx.asked.push(Ask::Dialog(Dialog::Block { id, block: !blocked }));
    }
}

fn manage(rows: &mut Rows, cx: &mut Cx, p: &Persona) {
    let id = p.steam_id;
    nickname(rows, cx, p);
    let favorite = cx.favorites.contains(&id);
    if rows.item(if favorite { t!("Remove from Favorites|friends") } else { t!("Add to Favorites|friends") }) {
        if favorite { cx.favorites.retain(|f| *f != id) } else { cx.favorites.push(id) }
    }
    if rows.item(t!("Categorize…")) {
        cx.asked.push(Ask::Dialog(Dialog::categorize(cx.state, id)));
    }
    if rows.item(t!("Remove as Friend")) {
        cx.asked.push(Ask::Dialog(Dialog::Remove(id)));
    }
    names(rows, cx, id);
    block(rows, cx, id, false);
}

/// "Recent Names" with the names that somebody had before.
fn names(rows: &mut Rows, cx: &mut Cx, id: SteamId) {
    let client = cx.client;
    let known = cx.state.aliases.get(&id);
    rows.submenu(t!("Recent Names"), |rows| {
        let ask = rows.ui.scope_id().with(("asked-names", id));
        if known.is_none() && !rows.ui.data(|d| d.get_temp::<bool>(ask).unwrap_or(false)) {
            rows.ui.data_mut(|d| d.insert_temp(ask, true));
            client.send(Command::LoadAliases { steam_id: id });
        }
        match known {
            None => rows.dead(t!("Loading...")),
            Some(Ok(list)) if !list.is_empty() => list.iter().for_each(|a| rows.dead(&a.name)),
            Some(_) => rows.dead(t!("None|steam")),
        }
    });
}

impl Rows<'_> {
    /// A line that only tells something.
    fn dead(&mut self, label: &str) {
        self.off(label, Row::default());
    }

    fn off(&mut self, label: &str, look: Row) {
        let Rows { ui, line, inset } = self;
        let mut line = line.take();
        ui.add_enabled_ui(false, |ui| {
            let mut rows = Rows { ui, line: line.take(), inset: *inset };
            // Its words are as bright as those of an entry.
            rows.ui.visuals_mut().disabled_alpha = 1.0;
            rows.row(label, look);
        });
        self.line = Some(hex(0x464c52));
    }
}

/// The dark blocks at the end: the game I play, to invite somebody to, and the
/// game they play.
fn games(rows: &mut Rows, cx: &mut Cx, p: &Persona) {
    use crate::shell::Invite;
    let friend = cx.state.friends.get(&p.steam_id) == Some(&Relationship::Friend);
    let theirs = p.game_app_id.filter(|_| p.in_game());
    let mine = cx.state.playing;
    let invites = if friend { crate::shell::invite_options(cx.state) } else { Vec::new() };
    let offer = |rows: &mut Rows, cx: &mut Cx| {
        // The first one is the best: the lobby, the game, or only its name.
        if let Some((invite, _)) = invites.first() {
            let label = if matches!(invite, Invite::Lobby(..)) { t!("Invite to Game") } else { t!("Invite to Play") };
            if rows.play(label, false) {
                crate::shell::send_invite(cx.state, cx.client, p, invite.clone(), cx.actions);
            }
        }
    };
    if let Some(app) = mine.filter(|app| friend && theirs != Some(*app)) {
        let name = cx.state.app_name(app).unwrap_or_default().to_owned();
        rows.game(cx.state, Some(app), &name);
        offer(rows, cx);
    }
    let Some(app) = theirs else { return };
    let name = super::friends::game_name(cx.state, p);
    rows.game(cx.state, Some(app), &name);
    let owned = cx.state.apps.as_ref().is_some_and(|a| a.contains_key(&app));
    if owned && let Some((friend, connect)) = p.join().filter(|_| friend) && rows.play(t!("Join Game|steam"), true) {
        cx.actions.push(Action::JoinGame { app_id: app, friend, connect });
    }
    if owned && mine != Some(app) && rows.play(t!("Launch Game"), true) {
        cx.asked.push(Ask::Launch(app));
    }
    // Steam offers it for every game: the page asks the friend if need be.
    if friend && rows.play(t!("Watch Game"), false) {
        cx.go(crate::builtin::community_home::PAGE, format!("watch:{}", p.steam_id));
    }
    if let Some(addr) = p.server.clone().filter(|_| friend) && rows.play(t!("Game Info"), false) {
        cx.client.send(Command::QueryServer { addr: addr.clone() });
        cx.asked.push(Ask::Dialog(Dialog::Server { name: p.display_name(), game: app, addr }));
    }
    if mine != Some(app) && rows.play(t!("Store Page"), false) {
        cx.go("store", format!("app:{app}"));
    }
    if rows.play(t!("Community Hub"), false) {
        cx.go("hub", app.to_string());
    }
    if mine == Some(app) {
        offer(rows, cx);
    }
}

/// The menu of a game that a message is about. `again` connects once more to the
/// friend who runs it.
pub(super) fn game(rows: &mut Rows, state: &client::State, app: AppId, name: &str, again: Option<Action>, asked: &mut Option<Action>) {
    rows.game(state, Some(app), name);
    if again.is_some() && rows.play(t!("Connect"), true) {
        *asked = again;
    }
    let owned = state.apps.as_ref().is_some_and(|a| a.contains_key(&app));
    if owned && state.playing != Some(app) && rows.play(t!("Launch Game"), true) {
        *asked = Some(accept_invite(&model::GameInvite { app_id: app, ..Default::default() }, 0));
    }
    let page = |page: &str, arg: String| Some(Action::Navigate { page: page.into(), arg: Some(arg) });
    if rows.play(t!("Store Page"), false) {
        *asked = page("store", format!("app:{app}"));
    }
    if rows.play(t!("Community Hub"), false) {
        *asked = page("hub", app.to_string());
    }
}

/// The menu of a person inside a chat: a tab, a message, the list of members.
/// `more` adds what only that place has, before everything else. Over it stands
/// the volume of somebody who is in a voice chat with me. `group` as in [`person_rows`].
pub(super) fn person_in_chat(resp: &Response, cx: &mut Cx, p: &Persona, in_chat: bool, group: Option<(&ChatGroup, &mut Option<GroupModal>)>, more: impl FnOnce(&mut Rows, &mut Cx)) {
    context(resp, |rows| {
        if p.steam_id != cx.state.steam_id && cx.state.voice.call.as_ref().is_some_and(|c| c.people.iter().any(|one| one.steam_id == p.steam_id)) {
            rows.place(|ui| voice::volume(ui, cx.state, cx.client, p.steam_id));
            rows.line = Some(hex(0x464c52));
        }
        more(rows, cx);
        person_rows(rows, cx, p, in_chat, group);
    });
}

// ---------- groups and group chats ----------

/// The menu of the title of a group.
pub(super) fn group(resp: &Response, cx: &mut Cx, of: Of) {
    context(resp, |rows| match of {
        Of::Game(app) => {
            if cx.state.apps.as_ref().is_some_and(|a| a.contains_key(&app)) && rows.item(t!("View Game in Library")) {
                cx.go("library", app.to_string());
            }
            if rows.item(t!("Store Page")) {
                cx.go("store", format!("app:{app}"));
            }
            if rows.item(t!("Community Hub")) {
                cx.go("hub", app.to_string());
            }
        }
        Of::Category(id) => {
            if rows.item(t!("Manage Category")) {
                cx.asked.extend(Dialog::edit(cx.state, id).map(Ask::Dialog));
            }
            if rows.item(t!("Remove Category")) {
                cx.client.send(Command::DeleteFriendCategory { id });
            }
            create(rows, cx);
        }
        Of::Other => create(rows, cx),
    });
}

/// The menu of the ground under the friends.
pub(super) fn ground(resp: &Response, cx: &mut Cx) {
    context(resp, |rows| create(rows, cx));
}

fn create(rows: &mut Rows, cx: &mut Cx) {
    if rows.item(t!("Create Category")) {
        cx.asked.push(Ask::Dialog(Dialog::new_category(None)));
    }
}

/// What one may do to a member of a group: kick, ban, give roles. The question
/// that follows goes to `asks`. `me`: my account.
pub(super) fn moderation(rows: &mut Rows, client: &impl Sender, g: &ChatGroup, me: u32, p: &Persona, asks: &mut Option<GroupModal>) {
    let id = p.steam_id;
    // Who wrote a message can have left since. Of a large group only some members are known.
    if !g.virtualized_members && !g.members.iter().any(|m| m.steam_id == id) {
        return;
    }
    if g.may_act_on(me, ChatRight::Kick, id) && rows.item(t!("Kick|steam")) {
        *asks = Some(GroupModal::kick(g.id, id, p.display_name()));
    }
    if g.may_act_on(me, ChatRight::Ban, id) && rows.item(t!("Ban|steam")) {
        *asks = Some(GroupModal::ConfirmBan { group_id: g.id, steam_id: id, name: p.display_name() });
    }
    roles(rows, client, g, me, id);
}

/// "Edit Roles", or "View Roles" for who cannot give any: the roles of a
/// member, with a tick at those they have. The menu stays open.
fn roles(rows: &mut Rows, client: &impl Sender, g: &ChatGroup, me: u32, of: SteamId) {
    let owner = of == g.owner_id;
    // Of a large group Steam sends members without their roles.
    let Some(has) = g.members.iter().find(|m| m.steam_id == of).map(|m| &m.role_ids).filter(|r| owner || !r.is_empty()) else { return };
    let mut list: Vec<_> = g.roles.iter().filter(|r| has.contains(&r.role_id) || g.may_assign_role(me, r.role_id)).collect();
    list.sort_by_key(|r| (r.role_id == g.default_role_id, r.role_id));
    let gives = !owner && list.iter().any(|r| g.may_assign_role(me, r.role_id));
    rows.submenu(if gives { t!("Edit Roles|menu") } else { t!("View Roles") }, |rows| {
        if owner {
            return rows.dead(t!("Owner|group"));
        }
        for role in list {
            let (id, name) = (role.role_id, super::group_settings::role_name(g, role));
            let on = has.contains(&id);
            let look = Row { left: 26.0, tick: Some(on), ..Row::default() };
            if !g.may_assign_role(me, id) {
                rows.off(&name, look);
            } else if rows.row(&name, look).clicked() {
                let change = if on { GroupChange::TakeRole { steam_id: of, role: id } } else { GroupChange::GiveRole { steam_id: of, role: id } };
                client.send(Command::ChangeGroup { group_id: g.id, change });
            }
        }
    });
}

/// The menu of a group chat.
pub(super) fn chat(resp: &Response, cx: &mut Cx, g: &ChatGroup, name: &str) {
    context(resp, |rows| {
        if rows.item(t!("Open chat window")) {
            cx.asked.push(Ask::Chat(ChatTarget::Group(g.id)));
        }
        if rows.item(t!("Leave Group Chat")) {
            super::friends::leave(cx, g, name);
        }
        let list = &mut cx.saved.favorite_chats;
        let favorite = list.contains(&g.id);
        if rows.item(if favorite { t!("Remove from Favorites|friends") } else { t!("Add to Favorites|friends") }) {
            if favorite { list.retain(|c| *c != g.id) } else { list.push(g.id) }
        }
    });
}

/// A menu with the look of this file that a click on `button` opens.
pub(super) fn under(button: &Response, align: egui::RectAlign, add: impl FnOnce(&mut Rows)) {
    dressed(Popup::menu(button)).id(popup_id(button.id)).align(align).show(|ui| filled(ui, add));
}

/// The menu of a message or of anything else in a chat.
pub(super) fn plain(resp: &Response, add: impl FnOnce(&mut Rows)) {
    context(resp, add);
}

