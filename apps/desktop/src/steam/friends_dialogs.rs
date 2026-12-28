//! The questions about friends: nicknames, categories, removing, blocking.

use super::friends::{main_name, nickname};
use crate::app::SteamApp;
use client::{Client, Command, LaunchArgs, State as Steam};
use egui::{Id, Key, ScrollArea, Ui};
use i18n::t;
use model::{AppId, GroupChatId, Relationship, SteamId};
use std::collections::BTreeSet;
use ui::steam_style::{self as s, Look, hex};
use ui::widgets::{self as w, EditMenu};

#[derive(Clone, Debug, PartialEq)]
pub enum Dialog {
    Nickname { id: SteamId, text: String },
    /// Remove a friend, or take back an invitation.
    Remove(SteamId),
    Block { id: SteamId, block: bool },
    /// Ignore all these requests.
    IgnoreAll(Vec<SteamId>),
    /// The server that a friend plays on.
    Server { name: String, game: AppId, addr: String },
    /// The categories that a friend is in: those that are ticked, and those that
    /// were when the dialog opened.
    Categorize { id: SteamId, on: BTreeSet<i32>, was: BTreeSet<i32> },
    /// A category, or a new one.
    Category { name: String, members: BTreeSet<SteamId>, filter: String, was: Option<Before> },
    /// Ask a friend into a group chat, onto which they were pulled, or into one of
    /// its voice channels.
    Invite { friend: SteamId, group: GroupChatId, room: Option<model::ChatRoomId> },
}

/// A category as it was when its dialog opened. Another client may change it
/// meanwhile, and only what was changed in the dialog goes to Steam.
#[derive(Clone, Debug, PartialEq)]
pub struct Before {
    id: i32,
    name: String,
    members: BTreeSet<SteamId>,
}

impl Dialog {
    /// The categories of a friend. Without any, the first one is made.
    pub fn categorize(state: &Steam, id: SteamId) -> Self {
        if state.friend_categories.is_empty() {
            return Self::new_category(Some(id));
        }
        let on: BTreeSet<i32> = state.friend_categories.iter().filter(|c| c.members.contains(&id)).map(|c| c.id).collect();
        Self::Categorize { id, was: on.clone(), on }
    }

    pub fn new_category(first: Option<SteamId>) -> Self {
        Self::Category { name: String::new(), members: first.into_iter().collect(), filter: String::new(), was: None }
    }

    pub fn edit(state: &Steam, id: i32) -> Option<Self> {
        let c = state.friend_categories.iter().find(|c| c.id == id)?;
        let was = Before { id, name: c.name.clone(), members: c.members.iter().copied().collect() };
        Some(Self::Category { name: was.name.clone(), members: was.members.clone(), filter: String::new(), was: Some(was) })
    }
}

/// What a frame of a dialog leads to.
enum Next {
    Stay,
    Close,
    /// Another one in its place.
    Open(Dialog),
}

/// Shows the dialog that is open, in the window it was opened from.
pub fn show(app: &mut SteamApp, ctx: &egui::Context) {
    let Some((window, mut dialog)) = app.steam.friends.dialog.take() else { return };
    if window != ctx.viewport_id() {
        app.steam.friends.dialog = Some((window, dialog));
        return;
    }
    // It fits in a window of 226 points.
    let width = (ctx.content_rect().width() - 64.0).clamp(170.0, 420.0);
    let modal = w::modal(ctx, Id::unique("steam-friend-dialog")).show(ctx, |ui| {
        ui.set_width(width);
        ui.spacing_mut().item_spacing.y = 8.0;
        contents(ui, &app.state, &app.client, &app.local, &mut dialog)
    });
    let next = if modal.should_close() { Next::Close } else { modal.inner };
    app.steam.friends.dialog = match next {
        Next::Close => None,
        Next::Stay => Some((window, dialog)),
        Next::Open(other) => Some((window, other)),
    };
}

fn contents(ui: &mut Ui, state: &Steam, client: &Client, local: &local::LocalState, dialog: &mut Dialog) -> Next {
    let name = |id: SteamId| state.persona(id).display_name();
    let enter = ui.input(|i| i.key_pressed(Key::Enter));
    match dialog {
        Dialog::Nickname { id, text } => {
            let has = state.persona(*id).nickname.is_some_and(|n| !n.is_empty());
            s::dialog_title(ui, if has { t!("Change Nickname") } else { t!("Add Nickname") }, false);
            s::dialog_text(ui, if has { t!("Give this friend a different nickname.") } else { t!("Give this friend a lasting nickname, so you know who it is.") });
            let field = s::input(ui, text, t!("Enter a nickname"), ui.available_width(), false).with_edit_menu();
            w::autofocus(&field, true);
            let picked = choice(ui, (t!("OK"), Look::Blue, true));
            // Enter counts in the field; on a button it is a click on that one.
            if picked == Some(true) || (enter && field.lost_focus()) {
                let nickname = Some(text.trim().to_owned()).filter(|n| !n.is_empty());
                client.send(Command::SetNickname { steam_id: *id, nickname });
                return Next::Close;
            }
            closes(picked)
        }
        Dialog::Remove(id) => {
            let sent = state.friends.get(id) == Some(&Relationship::RequestInitiator);
            let title = if sent { t!("Cancel Invitation") } else { t!("Remove as Friend") };
            s::dialog_title(ui, title, true);
            let text = if sent { t!("Cancel the invitation you sent to {name}?", name = name(*id)) } else { t!("Remove {name} from your friends list?", name = name(*id)) };
            s::dialog_text(ui, &text);
            confirm(ui, (if sent { t!("Confirm") } else { title }, Look::Red, true), || client.send(Command::RemoveFriend { steam_id: *id }))
        }
        Dialog::Block { id, block } => {
            let title = if *block { t!("Block All Communication") } else { t!("Unblock All Communication") };
            s::dialog_title(ui, title, *block);
            let text = if *block {
                t!("Block all communication with {name}? You can no longer send each other direct messages, and you get no more notifications about this person's messages or invites.", name = name(*id))
            } else {
                t!("Unblock all communication with {name}?", name = name(*id))
            };
            s::dialog_text(ui, &text);
            confirm(ui, (title, if *block { Look::Red } else { Look::Blue }, true), || client.send(Command::BlockFriend { steam_id: *id, block: *block }))
        }
        Dialog::IgnoreAll(ids) => {
            s::dialog_title(ui, t!("Ignore All Friend Requests"), true);
            s::dialog_text(ui, t!("Ignore every friend request that is waiting for an answer?"));
            confirm(ui, (t!("Confirm"), Look::Red, true), || ids.iter().for_each(|id| client.send(Command::RemoveFriend { steam_id: *id })))
        }
        Dialog::Server { name, game, addr } => server(ui, state, client, local, name, *game, addr),
        Dialog::Categorize { id, on, was } => {
            s::dialog_title(ui, &format!("{} {}", t!("MANAGE CATEGORIES FOR"), name(*id)), false);
            s::field_title(ui, t!("CATEGORIES"));
            ScrollArea::vertical().max_height((ui.ctx().content_rect().height() - 330.0).clamp(80.0, 300.0)).show(ui, |ui| {
                for c in &state.friend_categories {
                    let mut checked = on.contains(&c.id);
                    if s::check(ui, &mut checked, &c.name).changed() && !on.remove(&c.id) {
                        on.insert(c.id);
                    }
                }
            });
            if s::button(ui, t!("ADD NEW CATEGORY"), Look::Grey).clicked() {
                return Next::Open(Dialog::new_category(Some(*id)));
            }
            let picked = choice(ui, (t!("OK"), Look::Blue, true));
            if picked == Some(true) {
                for c in &state.friend_categories {
                    let is = on.contains(&c.id);
                    if is != was.contains(&c.id) && is != c.members.contains(id) {
                        let (add, remove) = if is { (vec![*id], vec![]) } else { (vec![], vec![*id]) };
                        client.send(Command::EditFriendCategory { id: c.id, name: c.name.clone(), add, remove });
                    }
                }
            }
            closes(picked)
        }
        Dialog::Category { name, members, filter, was } => {
            let now = was.as_ref().and_then(|was| state.friend_categories.iter().find(|c| c.id == was.id));
            if was.is_some() && now.is_none() {
                // It was removed elsewhere.
                return Next::Close;
            }
            s::dialog_title(ui, if was.is_some() { t!("Manage Category") } else { t!("Create Category") }, false);
            let field = s::field(ui, t!("Category Name"), name, false).with_edit_menu();
            w::autofocus(&field, true);
            s::field_title(ui, t!("Friends in Category"));
            s::search(ui, filter, t!("Search Friends"), ui.available_width(), 32.0);
            tick_friends(ui, state, filter, members, |_| true, 390.0);
            let ready = !name.trim().is_empty();
            let picked = choice(ui, (t!("OK"), Look::Blue, ready));
            if picked == Some(true) || (enter && ready && field.lost_focus()) {
                let name = name.trim().to_owned();
                match (was, now) {
                    (Some(was), Some(c)) => {
                        let add: Vec<_> = members.difference(&was.members).copied().filter(|m| !c.members.contains(m)).collect();
                        let remove: Vec<_> = was.members.difference(members).copied().filter(|m| c.members.contains(m)).collect();
                        let name = if name == was.name { c.name.clone() } else { name };
                        if name != c.name || !add.is_empty() || !remove.is_empty() {
                            client.send(Command::EditFriendCategory { id: c.id, name, add, remove });
                        }
                    }
                    _ => client.send(Command::CreateFriendCategory { name, friends: members.iter().copied().collect() }),
                }
                return Next::Close;
            }
            closes(picked)
        }
        Dialog::Invite { friend, group, room } => {
            let Some(g) = state.chat_groups.get(group) else { return Next::Close };
            let group_name = state.group_display_name(g);
            let voice = room.and_then(|room| g.channel(room)).is_some_and(|r| r.voice_allowed);
            s::dialog_title(ui, if voice { t!("Invite to Voice Channel") } else { t!("Invite to Group Chat") }, false);
            let refused = if g.members.iter().any(|m| m.steam_id == *friend) {
                Some(t!("{name} is already in '{group}'", name = name(*friend), group = group_name))
            } else if !g.effective_permissions(model::steam_id_to_account(state.steam_id)).can_invite {
                Some(t!("This Group Chat does not let you invite new members.").to_owned())
            } else {
                None
            };
            if let Some(refused) = refused {
                s::dialog_text(ui, &refused);
                return closes(s::dialog_choice(ui, &[(t!("OK"), Look::Blue, true)], Some(0)).map(|_| true));
            }
            let text = if voice { t!("Ask {name} to join the voice channel '{group}'?", name = name(*friend), group = group_name) } else { t!("Send {name} an invite to the group chat '{group}'?", name = name(*friend), group = group_name) };
            s::dialog_text(ui, &text);
            let picked = choice(ui, (t!("Invite"), Look::Blue, true));
            if picked == Some(true) {
                client.send(Command::InviteToChatGroup { group_id: *group, chat_id: *room, friend: *friend });
            }
            closes(picked)
        }
    }
}

/// The friends that `filter` finds and `shown` lets through, each with a box to
/// tick. `rest` is the height of all the other parts of the dialog.
pub(super) fn tick_friends(ui: &mut Ui, state: &Steam, filter: &str, ticked: &mut BTreeSet<SteamId>, shown: impl Fn(SteamId) -> bool, rest: f32) {
    let has = |name: &str| model::contains_ignore_case(name, filter.trim());
    ScrollArea::vertical().auto_shrink([false, true]).max_height((ui.ctx().content_rect().height() - rest).clamp(80.0, 260.0)).show(ui, |ui| {
        for (friend, persona) in state.friend_refs().into_iter().filter(|(id, _)| shown(*id)) {
            let Some(p) = persona.filter(|p| has(&p.name) || nickname(p).is_some_and(has)) else { continue };
            let label = nickname(p).map_or_else(|| main_name(p).to_owned(), |nick| format!("{} ({nick})", main_name(p)));
            let mut on = ticked.contains(&friend);
            if s::check(ui, &mut on, label).changed() && !ticked.remove(&friend) {
                ticked.insert(friend);
            }
        }
    });
}

fn closes(picked: Option<bool>) -> Next {
    if picked.is_some() { Next::Close } else { Next::Stay }
}

/// "Cancel" beside the button that runs `yes`. It opens with the keyboard on
/// "Cancel", since nothing here can be taken back.
fn confirm(ui: &mut Ui, main: (&str, Look, bool), yes: impl FnOnce()) -> Next {
    let picked = choice(ui, main);
    if picked == Some(true) {
        yes();
    }
    closes(picked)
}

/// The main button and "Cancel", as `dialog_buttons` has them, or one over the
/// other in a window where they do not fit. True for the main one.
pub(super) fn choice(ui: &mut Ui, (label, look, ready): (&str, Look, bool)) -> Option<bool> {
    let cancel = t!("Cancel");
    let wide = |text: &str| ui.painter().layout_no_wrap(text.to_owned(), w::font(14.0), hex(0)).size().x + 32.0;
    // The title says it too: in the narrowest window a short word will do.
    let label = if wide(label) > ui.available_width() { t!("Confirm") } else { label };
    if wide(label).max(124.0) + 14.0 + wide(cancel).max(124.0) <= ui.available_width() {
        return s::dialog_choice(ui, &[(label, look, ready), (cancel, Look::Grey, true)], None).map(|n| n == 0);
    }
    ui.add_space(8.0);
    let full = ui.available_width();
    let main = ui.add_enabled_ui(ready, |ui| s::button_sized(ui, label, look, 32.0, 13.0, full)).inner.clicked();
    let other = s::button_sized(ui, cancel, Look::Grey, 32.0, 13.0, full).clicked();
    if main { Some(true) } else { other.then_some(false) }
}

/// What the server of a friend answers.
fn server(ui: &mut Ui, state: &Steam, client: &Client, local: &local::LocalState, name: &str, game: AppId, addr: &str) -> Next {
    s::dialog_title(ui, t!("Game Info"), false);
    s::dialog_text(ui, &format!("{} · {name}", state.app_name(game).unwrap_or_default()));
    match state.servers.get(addr) {
        None => s::dialog_text(ui, t!("Asking the server…")),
        Some(Err(e)) => s::dialog_text(ui, e),
        Some(Ok(info)) => {
            let yes = |on: bool| if on { t!("Yes") } else { t!("No") };
            let bots = if info.bots > 0 { format!(" (+{} bots)", info.bots) } else { String::new() };
            let rows = [
                (t!("Name"), info.name.clone()),
                (t!("Map"), info.map.clone()),
                (t!("Players"), format!("{} / {}{bots}", info.players, info.max_players)),
                (t!("Ping"), format!("{} ms", info.ping_ms)),
                (t!("Anti-cheat"), if info.vac { "VAC".to_owned() } else { "—".to_owned() }),
                (t!("Password"), yes(info.password).to_owned()),
                (t!("Address"), addr.to_owned()),
            ];
            egui::Grid::new("friend-server").num_columns(2).spacing(egui::vec2(14.0, 6.0)).show(ui, |ui| {
                for (label, value) in rows {
                    ui.label(w::text(label, 13.0, s::TEXT_DIM));
                    ui.add(egui::Label::new(w::text(value, 13.0, s::TEXT)).truncate());
                    ui.end_row();
                }
            });
        }
    }
    let here = local.games.iter().find(|g| g.app_id == game);
    let labels = [t!("Join Game|steam"), t!("Refresh"), t!("Close")];
    let buttons = [(labels[0], Look::Green, here.is_some()), (labels[1], Look::Grey, true), (labels[2], Look::Grey, true)];
    let picked = if ui.available_width() > 420.0 - 1.0 {
        s::dialog_buttons(ui, &buttons)
    } else {
        let full = ui.available_width();
        ui.add_space(8.0);
        buttons.iter().position(|(label, look, on)| ui.add_enabled_ui(*on, |ui| s::button_sized(ui, label, *look, 32.0, 13.0, full)).inner.clicked())
    };
    match (picked, here) {
        (Some(0), Some(g)) => {
            client.send(Command::Launch { app_id: game, install_dir: g.install_dir.clone(), args: LaunchArgs::connect(format!("+connect {addr}")) });
            Next::Close
        }
        (Some(1), _) => {
            client.send(Command::QueryServer { addr: addr.to_owned() });
            Next::Stay
        }
        (Some(2), _) => Next::Close,
        _ => Next::Stay,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use model::FriendCategory;

    fn steam() -> Steam {
        Steam {
            friend_categories: vec![FriendCategory { id: 1, name: "Raid".into(), members: vec![7, 8] }, FriendCategory { id: 2, name: "Chess".into(), members: vec![] }],
            ..Default::default()
        }
    }

    #[test]
    fn a_friend_without_any_category_gets_the_first_one() {
        assert_eq!(Dialog::categorize(&Steam::default(), 7), Dialog::new_category(Some(7)));
        assert_eq!(Dialog::categorize(&steam(), 7), Dialog::Categorize { id: 7, on: [1].into(), was: [1].into() });
        let was = Before { id: 1, name: "Raid".into(), members: [7, 8].into() };
        assert_eq!(Dialog::edit(&steam(), 1), Some(Dialog::Category { name: "Raid".into(), members: [7, 8].into(), filter: String::new(), was: Some(was) }));
        assert_eq!(Dialog::edit(&steam(), 9), None);
    }

    /// Shows `dialog` and clicks the button with this label.
    fn click(state: &Steam, dialog: &mut Dialog, width: f32, label: &str) -> Vec<String> {
        let ctx = egui::Context::default();
        ui::install_fonts(&ctx);
        ui::Theme { widget_style: ui::WidgetStyle::Steam, ..ui::Theme::nevko() }.apply(&ctx);
        let (tx, mut sent) = tokio::sync::mpsc::unbounded_channel();
        let (client, local) = (Client::from_sender(tx), local::LocalState::default());
        let mut at = egui::Pos2::ZERO;
        for step in 0..5 {
            let button = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
            let events = match step {
                2 => vec![egui::Event::PointerMoved(at)],
                3 => vec![button(true)],
                4 => vec![button(false)],
                _ => vec![],
            };
            let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 700.0));
            let mut out = ctx.run_ui(egui::RawInput { screen_rect: Some(screen), events, time: Some(step as f64 * 0.1), ..Default::default() }, |ui| {
                ui.set_width(width);
                contents(ui, state, &client, &local, dialog);
            });
            out.textures_delta.clear();
            let texts = super::super::settings_window::texts(&out.shapes);
            let found = texts.iter().rev().find(|t| t.0 == label).unwrap_or_else(|| panic!("no {label:?} in {texts:?}"));
            assert!(found.1.right() <= width, "{label} ends at {} of {width}", found.1.right());
            at = found.1.center();
        }
        std::iter::from_fn(|| sent.try_recv().ok()).map(|c| format!("{c:?}")).collect()
    }

    /// Presses these keys in `dialog`, one after the other, until it closes.
    fn press(dialog: &mut Dialog, keys: &[Key]) -> Vec<String> {
        let ctx = egui::Context::default();
        ui::install_fonts(&ctx);
        ui::Theme { widget_style: ui::WidgetStyle::Steam, ..ui::Theme::nevko() }.apply(&ctx);
        let (tx, mut sent) = tokio::sync::mpsc::unbounded_channel();
        let (client, state, local) = (Client::from_sender(tx), steam(), local::LocalState::default());
        let mut time = 0.0;
        let mut frame = |key: Option<Key>| {
            time += 0.1;
            let events = key.map(|key| egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() }).into_iter().collect();
            let mut closed = false;
            let mut out = ctx.run_ui(egui::RawInput { events, time: Some(time), ..Default::default() }, |ui| {
                ui.set_width(372.0);
                closed |= matches!(contents(ui, &state, &client, &local, dialog), Next::Close);
            });
            out.textures_delta.clear();
            closed
        };
        frame(None);
        for key in keys {
            frame(None);
            if frame(Some(*key)) {
                break;
            }
        }
        std::iter::from_fn(|| sent.try_recv().ok()).map(|c| format!("{c:?}")).collect()
    }

    #[test]
    fn enter_saves_a_nickname_but_not_on_cancel() {
        let mut dialog = Dialog::Nickname { id: 7, text: "Pix".into() };
        let saved = ["SetNickname { steam_id: 7, nickname: Some(\"Pix\") }"];
        assert_eq!(press(&mut dialog, &[Key::Enter]), saved);
        // Tab goes from the field over one button to the other.
        let sent = [1, 2].map(|n| press(&mut dialog, &[&vec![Key::Tab; n][..], &[Key::Enter]].concat()));
        assert_eq!(sent.iter().filter(|s| **s == saved).count(), 1, "{sent:?}");
        assert_eq!(sent.iter().filter(|s| s.is_empty()).count(), 1, "{sent:?}");
    }

    #[test]
    fn only_what_changed_goes_to_steam() {
        let state = steam();
        let mut dialog = Dialog::Categorize { id: 7, on: [2].into(), was: [1].into() };
        assert_eq!(click(&state, &mut dialog, 372.0, "OK"), [
            "EditFriendCategory { id: 1, name: \"Raid\", add: [], remove: [7] }",
            "EditFriendCategory { id: 2, name: \"Chess\", add: [7], remove: [] }",
        ]);
        let mut dialog = Dialog::edit(&state, 1).unwrap();
        let Dialog::Category { name, members, .. } = &mut dialog else { panic!() };
        (*name, *members) = (" Raids ".into(), [8, 9].into());
        assert_eq!(click(&state, &mut dialog, 372.0, "OK"), ["EditFriendCategory { id: 1, name: \"Raids\", add: [9], remove: [7] }"]);
        let mut dialog = Dialog::Category { name: "New".into(), members: [8].into(), filter: String::new(), was: None };
        assert_eq!(click(&state, &mut dialog, 372.0, "Cancel"), Vec::<String>::new());
        assert_eq!(click(&state, &mut dialog, 372.0, "OK"), ["CreateFriendCategory { name: \"New\", friends: [8] }"]);
    }

    #[test]
    fn a_change_from_another_client_is_not_undone() {
        let mut state = steam();
        let (mut edit, mut which) = (Dialog::edit(&state, 1).unwrap(), Dialog::categorize(&state, 5));
        let mut mine = edit.clone();
        state.apply(&client::Event::FriendCategoryChanged { id: 1, name: Some("Raiders".into()), add: vec![5, 9], remove: vec![] });
        assert_eq!(click(&state, &mut edit, 372.0, "OK"), Vec::<String>::new());
        assert_eq!(click(&state, &mut which, 372.0, "OK"), Vec::<String>::new());
        // What was changed here goes out under the new name.
        let Dialog::Category { members, .. } = &mut mine else { panic!() };
        members.remove(&8);
        assert_eq!(click(&state, &mut mine, 372.0, "OK"), ["EditFriendCategory { id: 1, name: \"Raiders\", add: [], remove: [8] }"]);
        // Without the category there is nothing left to edit.
        state.apply(&client::Event::FriendCategoryDeleted(1));
        let ctx = egui::Context::default();
        let (tx, _sent) = tokio::sync::mpsc::unbounded_channel();
        let (client, local) = (Client::from_sender(tx), local::LocalState::default());
        let mut out = ctx.run_ui(Default::default(), |ui| assert!(matches!(contents(ui, &state, &client, &local, &mut mine), Next::Close)));
        out.textures_delta.clear();
    }

    #[test]
    fn a_friend_is_asked_into_a_group_chat_only_where_that_works() {
        let mut state = Steam { steam_id: 1, ..steam() };
        state.chat_groups.insert(3, model::ChatGroup { id: 3, name: "Squad".into(), members: vec![model::ChatGroupMember { steam_id: 8, ..Default::default() }], role_actions: vec![Default::default()], ..Default::default() });
        let mut dialog = Dialog::Invite { friend: 7, group: 3, room: None };
        assert_eq!(click(&state, &mut dialog, 372.0, "OK"), Vec::<String>::new(), "no permission");
        state.chat_groups.get_mut(&3).unwrap().my_rank = 50;
        assert_eq!(click(&state, &mut dialog, 372.0, "Invite"), ["InviteToChatGroup { group_id: 3, chat_id: None, friend: 7 }"]);
        assert_eq!(click(&state, &mut Dialog::Invite { friend: 8, group: 3, room: None }, 372.0, "OK"), Vec::<String>::new(), "a member already");
    }

    #[test]
    fn the_buttons_fit_in_the_narrowest_window() {
        let mut dialog = Dialog::Block { id: 7, block: true };
        assert_eq!(click(&steam(), &mut dialog, 170.0, "Cancel"), Vec::<String>::new());
        assert_eq!(click(&steam(), &mut dialog, 170.0, "Confirm"), ["BlockFriend { steam_id: 7, block: true }"]);
    }
}
