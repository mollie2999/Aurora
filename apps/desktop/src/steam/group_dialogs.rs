//! The questions and forms of group chats, in place of `group_chat::modals`:
//! a new chat, invitations, channels, roles, notifications, leaving, kicking and
//! banning. The settings have a window, see `group_settings.rs`; here they stand
//! over a game, where no other window can open.

use super::friends_dialogs::{choice, tick_friends};
use crate::builtin::community::Sender;
use crate::builtin::group_chat::{GroupModal, GroupUiState, mute, parse_invite_code};
use client::{Command, State as Steam};
use egui::{Align, Color32, Id, Key, Role, Sense, Ui, WidgetInfo, pos2, vec2};
use i18n::t;
use model::{ChatGroup, GroupChange, GroupChatId, GroupInviteRef, SteamId, steam_id_to_account};
use ui::steam_style::{self as s, Look, hex};
use ui::widgets::{self as w, EditMenu};

/// The titles over fields, and texts without a color of their own.
const SOFT: Color32 = hex(0xacb2b8);
const GREY: Color32 = hex(0x969696);

/// How many links and banned people the settings show, as Aurora's own do.
const MOST: usize = 6;

pub fn show(ctx: &egui::Context, state: &Steam, client: &impl Sender, ui_state: &mut GroupUiState) -> bool {
    let Some(modal) = &mut ui_state.modal else { return true };
    // It fits in a window of 226 points.
    let most = if matches!(modal, GroupModal::Notifications { .. }) { 552.0 } else { 460.0 };
    let width = (ctx.content_rect().width() - 64.0).clamp(170.0, most);
    let shown = w::modal(ctx, Id::unique("group-chat-modal")).show(ctx, |ui| {
        ui.set_width(width);
        ui.spacing_mut().item_spacing.y = 8.0;
        contents(ui, state, client, modal)
    });
    if shown.inner || shown.should_close() {
        ui_state.modal = None;
    }
    true
}

/// One frame of a dialog. True when it is done.
fn contents(ui: &mut Ui, state: &Steam, client: &impl Sender, modal: &mut GroupModal) -> bool {
    let me = steam_id_to_account(state.steam_id);
    match modal {
        GroupModal::CreateGroup { name, filter, selected, with } => {
            let mut wanted = false;
            if let Some(friend) = with {
                s::dialog_title(ui, t!("Invite Friends|steam"), false);
                s::dialog_text(ui, &t!("Invite friends to chat with you and {name}", name = state.persona(*friend).display_name()));
            } else {
                s::dialog_title(ui, t!("Create a new chat"), false);
                wanted = text_field(ui, t!("Chat Name"), name);
            }
            s::field_title(ui, t!("Invite to group chat|steam"));
            s::search(ui, filter, t!("Search Friends"), ui.available_width(), 32.0);
            tick_friends(ui, state, filter, selected, |id| Some(id) != *with, 390.0);
            let (named, chosen) = (!name.trim().is_empty(), !selected.is_empty());
            let label = match (named, chosen) {
                (true, true) => t!("Create chat with friends"),
                (false, true) if with.is_none() => t!("Invite Friends|steam"),
                _ => t!("Create chat"),
            };
            let ready = chosen || named;
            answer(ui, (label, Look::Blue, ready), wanted, || {
                let invitees = selected.iter().copied().chain(*with).collect();
                client.send(Command::CreateChatGroup { name: named.then(|| name.trim().to_owned()), invitees });
            })
        }
        GroupModal::JoinByLink { input } => {
            s::dialog_title(ui, t!("Join group chat|steam"), false);
            s::dialog_text(ui, t!("Paste an invite link (s.team/chat/…) or invite code."));
            let field = s::input(ui, input, "https://s.team/chat/…", ui.available_width(), false).with_edit_menu();
            w::autofocus(&field, true);
            let code = parse_invite_code(input);
            answer(ui, (t!("Join"), Look::Blue, code.is_some()), entered(ui, &field), || client.send(Command::JoinChatGroup { group_id: None, chat_id: None, invite_code: code }))
        }
        GroupModal::InviteFriends { group_id, chat_id, filter, selected } => {
            let Some(g) = state.chat_groups.get(group_id) else { return true };
            let voice = chat_id.and_then(|c| g.channel(c)).is_some_and(|r| r.voice_allowed);
            s::dialog_title(ui, if voice { t!("Invite Friend to Voice") } else { t!("Invite to Group Chat") }, false);
            s::dialog_text(ui, &state.group_display_name(g));
            s::field_title(ui, t!("Select from your Friends List"));
            s::search(ui, filter, t!("Search Friends"), ui.available_width(), 32.0);
            tick_friends(ui, state, filter, selected, |id| voice || !g.members.iter().any(|m| m.steam_id == id), 330.0);
            answer(ui, (t!("Invite Friends|steam"), Look::Blue, !selected.is_empty()), false, || {
                for friend in selected.iter().copied() {
                    client.send(Command::InviteToChatGroup { group_id: *group_id, chat_id: *chat_id, friend });
                }
            })
        }
        GroupModal::GroupSettings { group_id, name, tagline, unread_muted, links_requested, bans_requested } => {
            let Some(g) = state.chat_groups.get(group_id) else { return true };
            let perms = g.effective_permissions(me);
            if perms.can_invite && !std::mem::replace(links_requested, true) {
                client.send(Command::LoadGroupInviteLinks { group_id: g.id });
            }
            if perms.can_ban && !std::mem::replace(bans_requested, true) {
                client.send(Command::LoadGroupBanList { group_id: g.id });
            }
            s::dialog_title(ui, t!("Group settings"), false);
            egui::ScrollArea::vertical().auto_shrink([false, true]).max_height((ui.ctx().content_rect().height() - 190.0).max(80.0)).show(ui, |ui| {
                if perms.can_change_tagline_avatar_name || !g.is_saved() {
                    s::field(ui, t!("Group Chat Name"), name, false).with_edit_menu();
                }
                if perms.can_change_tagline_avatar_name {
                    s::field(ui, t!("Tagline"), tagline, false).with_edit_menu();
                }
                s::check(ui, unread_muted, t!("Mute notifications"));
                if perms.can_invite {
                    links(ui, state, client, g.id);
                }
                if perms.can_ban {
                    bans(ui, state, client, g.id);
                }
            });
            answer(ui, (t!("Save"), Look::Blue, true), false, || save(client, g, perms.can_change_tagline_avatar_name, name.trim(), tagline.trim(), *unread_muted))
        }
        GroupModal::CreateChannel { group_id, name, allow_voice } => {
            s::dialog_title(ui, if *allow_voice { t!("Create new voice channel|group") } else { t!("Create new text channel") }, false);
            let wanted = text_field(ui, t!("Name for this channel:"), name);
            answer(ui, (t!("Create"), Look::Blue, !name.trim().is_empty()), wanted, || {
                client.send(Command::CreateChatChannel { group_id: *group_id, name: name.trim().to_owned(), allow_voice: *allow_voice });
            })
        }
        GroupModal::RenameChannel { group_id, chat_id, name } => {
            s::dialog_title(ui, t!("Rename channel"), false);
            let wanted = text_field(ui, t!("Channel name"), name);
            answer(ui, (t!("Save"), Look::Blue, !name.trim().is_empty()), wanted, || {
                client.send(Command::RenameChatChannel { group_id: *group_id, chat_id: *chat_id, name: name.trim().to_owned() });
            })
        }
        GroupModal::ConfirmLeave { group_id, name } => {
            let g = state.chat_groups.get(group_id);
            // The chat of a community group lets its members in again.
            let text = if g.is_some_and(|g| g.clan_id != 0) {
                t!("Leave the group chat '{name}'?", name = name)
            } else if g.is_some_and(|g| g.owner_id == state.steam_id) {
                t!("Leave the group chat '{name}'? You will stop being its owner, and to come back you will need a new invitation.", name = name)
            } else {
                t!("Leave the group chat '{name}'? To come back, you will need a new invitation.", name = name)
            };
            question(ui, t!("Leave Group Chat"), &text, || client.send(Command::LeaveChatGroup { group_id: *group_id }))
        }
        GroupModal::ConfirmKick { group_id, steam_id, name, seconds } => {
            s::dialog_title(ui, &format!("{} · {name}", t!("Kick|steam")), true);
            s::dialog_text(ui, t!("How long?"));
            let times = [(3600, t!("An hour")), (86_400, t!("A day (24 hours)")), (604_800, t!("A week"))];
            if let Some(chosen) = wide_list(ui, "kick", ui.available_width(), &times, *seconds) {
                *seconds = chosen;
            }
            answer(ui, (t!("Kick|steam"), Look::Red, true), false, || {
                client.send(Command::KickGroupMember { group_id: *group_id, steam_id: *steam_id, expiration_secs: *seconds });
            })
        }
        GroupModal::ConfirmBan { group_id, steam_id, name } => question(ui, t!("Ban|steam"), &t!("Ban {name} from this group chat?", name = name), || {
            client.send(Command::BanGroupMember { group_id: *group_id, steam_id: *steam_id, ban: true });
        }),
        GroupModal::ConfirmDeleteChannel { group_id, chat_id } => {
            question(ui, t!("Delete Channel|steam"), t!("Are you sure you want to delete this channel? What was written in it is lost."), || client.send(Command::DeleteChatChannel { group_id: *group_id, chat_id: *chat_id }))
        }
        GroupModal::Notifications { group_id } => {
            let Some(g) = state.chat_groups.get(group_id) else { return true };
            notifications(ui, state, client, g, me)
        }
        GroupModal::CreateRole { group_id, name } => {
            s::dialog_title(ui, t!("Add a new Role"), false);
            let wanted = text_field(ui, t!("Name for this Role:"), name);
            answer(ui, (t!("OK"), Look::Blue, !name.trim().is_empty()), wanted, || {
                client.send(Command::ChangeGroup { group_id: *group_id, change: GroupChange::CreateRole { name: name.trim().to_owned() } });
            })
        }
        GroupModal::ConfirmDeleteRole { group_id, role, name } => asks(ui, t!("Delete Role"), t!("Delete this role from the group?"), t!("Delete|steam"), name, || {
            client.send(Command::ChangeGroup { group_id: *group_id, change: GroupChange::DeleteRole { role: *role } });
        }),
        GroupModal::ConfirmRevoke { group_id, steam_id } => asks(ui, t!("Revoke Invite"), t!("Take this invite back?"), t!("Revoke|invite"), &person(state, *steam_id), || {
            client.send(Command::ChangeGroup { group_id: *group_id, change: GroupChange::RevokeInvite { steam_id: *steam_id } });
        }),
        GroupModal::ConfirmUnban { group_id, steam_id } => asks(ui, t!("Unban User"), t!("Lift the ban on this user?"), t!("Unban|steam"), &person(state, *steam_id), || {
            client.send(Command::BanGroupMember { group_id: *group_id, steam_id: *steam_id, ban: false });
        }),
        GroupModal::ConfirmDeleteLink { group_id, code } => asks(ui, t!("Delete Invite"), t!("Delete this invite link?"), t!("Delete|steam"), &GroupInviteRef::link_url(code), || {
            client.send(Command::DeleteGroupInviteLink { group_id: *group_id, code: code.clone() });
        }),
        GroupModal::Notice { title, text } => {
            s::dialog_title(ui, title, false);
            s::dialog_text(ui, text);
            s::dialog_buttons(ui, &[(t!("OK"), Look::Grey, true)]).is_some()
        }
        GroupModal::ConfirmDelete { group_id, chat_id, message, name } => {
            s::dialog_title(ui, t!("Delete Message"), true);
            s::dialog_text(ui, &t!("Delete this message from {name}?", name = name));
            answer(ui, (t!("Delete|steam"), Look::Red, true), false, || {
                client.send(Command::DeleteGroupMessages { group_id: *group_id, chat_id: *chat_id, messages: vec![*message] });
            })
        }
    }
}

/// The main button beside "Cancel". `wanted`: Enter was pressed in a field.
fn answer(ui: &mut Ui, main: (&str, Look, bool), wanted: bool, yes: impl FnOnce()) -> bool {
    let ready = main.2;
    let picked = choice(ui, main);
    if picked == Some(true) || wanted && ready {
        yes();
        return true;
    }
    picked.is_some()
}

/// A question before something that cannot be taken back.
fn question(ui: &mut Ui, title: &str, text: &str, yes: impl FnOnce()) -> bool {
    s::dialog_title(ui, title, true);
    s::dialog_text(ui, text);
    answer(ui, (title, Look::Red, true), false, yes)
}

/// [`question`] about one thing, which stands under the text in white. The
/// button says only what happens.
fn asks(ui: &mut Ui, title: &str, text: &str, button: &str, about: &str, yes: impl FnOnce()) -> bool {
    s::dialog_title(ui, title, true);
    s::dialog_text(ui, text);
    s::text(ui, about, 14.0, 20.0, Color32::WHITE);
    answer(ui, (button, Look::Red, true), false, yes)
}

fn person(state: &Steam, id: SteamId) -> String {
    let p = state.persona(id);
    if p.name.is_empty() { id.to_string() } else { p.display_name() }
}

/// The line between two parts of a page: lightest at a fifth of its length.
pub(super) fn rule(p: &egui::Painter, line: egui::Rect) {
    let (end, light) = (hex(0x393e47), hex(0x40464f));
    let (left, right) = line.split_left_right_at_fraction(0.2);
    w::gradient(p, left, end, light, true);
    w::gradient(p, right, light, end, true);
}

/// A check box before a longer text, as Steam's chats have it. True on a click.
pub(super) fn tick_line(ui: &mut Ui, text: &str, on: bool) -> bool {
    let format = egui::TextFormat { line_height: Some(19.0), ..egui::TextFormat::simple(s::font_light(16.0), GREY) };
    let mut job = egui::text::LayoutJob::single_section(text.to_owned(), format);
    job.wrap.max_width = ui.available_width() - 38.0;
    let words = ui.painter().layout_job(job);
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), words.size().y.max(22.0) + 8.0), Sense::click());
    resp.widget_info(|| WidgetInfo::selected(Role::CheckBox, true, on, text));
    let mark = egui::Rect::from_min_size(rect.min + vec2(4.0, 4.0), vec2(22.0, 22.0));
    let k = ui.ctx().animate_bool_with_time(resp.id.with("tick"), on, 0.18);
    s::check_mark(ui.painter(), mark, k, resp.hovered(), true);
    ui.painter().galley(rect.min + vec2(34.0, 4.0), words, GREY);
    s::focus(ui, &resp, mark, 2);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

/// A text in which the words `link` are one. True when they were clicked.
pub(super) fn text_with_link(ui: &mut Ui, text: &str, link: &str, font: egui::FontId, color: Color32) -> bool {
    let (before, after) = text.split_once(link).unwrap_or((text, ""));
    // A line of it is no higher than its letters.
    let high = std::mem::take(&mut ui.spacing_mut().interact_size.y);
    let clicked = ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        let part = |text: &str, color| egui::RichText::new(text).font(font.clone()).color(color);
        ui.label(part(before, color));
        let words = ui.add(egui::Label::new(part(link, Color32::WHITE).underline()).sense(Sense::click())).on_hover_cursor(egui::CursorIcon::PointingHand);
        words.widget_info(|| WidgetInfo::labeled(Role::Link, true, link));
        ui.label(part(after, color));
        words.clicked()
    });
    ui.spacing_mut().interact_size.y = high;
    clicked.inner
}

fn wants_settings() -> Id {
    Id::unique("group-dialog-to-settings")
}

/// Whether the dialog for the notifications of a group leads to the settings.
pub fn to_settings(ctx: &egui::Context) -> bool {
    ctx.data_mut(|d| d.remove_temp::<bool>(wants_settings())).is_some()
}

/// Which messages a group and its channels tell of. Each choice counts at once.
fn notifications(ui: &mut Ui, state: &Steam, client: &impl Sender, g: &ChatGroup, me: u32) -> bool {
    let change = |change| client.send(Command::ChangeGroup { group_id: g.id, change });
    s::dialog_title(ui, t!("Notifications"), false);
    let name = state.group_display_name(g).to_uppercase();
    let about = t!("for chatroom {name}", name = "\n").to_uppercase();
    let (before, after) = about.split_once('\n').unwrap_or((&about, ""));
    let mut job = egui::text::LayoutJob::default();
    for (text, color) in [(before, SOFT), (&name, Color32::WHITE), (after, SOFT)] {
        job.append(text, 0.0, egui::TextFormat::simple(s::font_light(13.0), color));
    }
    let words = s::cut_job(ui.painter(), job, ui.available_width());
    s::gap(ui, 10.0);
    let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), 19.0), Sense::hover());
    s::galley(ui.painter(), line.left_center(), Align::Min, words, SOFT);
    let levels = [
        (4, t!("Every message")),
        (3, t!("@all, @online, and @mentions only")),
        (2, t!("Direct @mentions only")),
        (1, t!("None|notify")),
    ];
    ui.add_space(19.0);
    s::field_title(ui, t!("Notify me for:"));
    s::gap(ui, 13.0);
    let level = g.notification_level();
    if let Some(level) = wide_list(ui, "group", ui.available_width(), &levels, level) {
        change(GroupChange::Notify { chat_id: None, level });
    }
    if level == 4 {
        s::gap(ui, 16.0);
    } else {
        s::gap(ui, 11.0);
        if tick_line(ui, t!("Show a mark as long as there are unread messages"), !g.unread_muted) {
            // Of a group that was muted in another look only the mark says that it is quiet.
            if level == 1 && g.desktop_notification_level != 1 {
                change(GroupChange::Notify { chat_id: None, level });
            }
            change(GroupChange::MarkUnread(g.unread_muted));
        }
        s::gap(ui, 14.0);
    }
    // The home channel has messages, and a voice channel only while I am in it.
    let mut rooms: Vec<_> = g.rooms.iter().filter(|r| r.id == g.default_chat_id || !r.voice_allowed || r.members_in_voice.contains(&me)).collect();
    rooms.sort_by_key(|r| (r.voice_allowed, r.sort_order, r.id));
    if rooms.len() > 1 || rooms.iter().any(|r| r.desktop_notification_level != 0) {
        let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
        rule(ui.painter(), line);
        let name_wide = (ui.available_width() * 0.35).min(172.0);
        let (head, _) = ui.allocate_exact_size(vec2(ui.available_width(), 19.0), Sense::hover());
        for (x, wide, text) in [(6.0, name_wide - 6.0, t!("Text Channels|steam")), (name_wide + 4.0, head.width() - name_wide - 4.0, t!("Setting override:"))] {
            let words = s::cut(ui.painter(), &text.to_uppercase(), s::font_light(13.0), SOFT, wide);
            s::galley(ui.painter(), pos2(head.left() + x, head.center().y), Align::Min, words, SOFT);
        }
        let own: Vec<(i32, &str)> = std::iter::once((0, t!("Don't override"))).chain(levels).collect();
        let most = (ui.ctx().content_rect().height() - 420.0).clamp(96.0, 330.0);
        egui::ScrollArea::vertical().auto_shrink([false, true]).max_height(most).show(ui, |ui| {
            ui.spacing_mut().item_spacing = vec2(0.0, 6.0);
            for room in rooms {
                ui.horizontal(|ui| {
                    let (name, _) = ui.allocate_exact_size(vec2(name_wide, 42.0), Sense::hover());
                    ui.painter().rect_filled(name, 3, Color32::from_rgba_unmultiplied(0x55, 0x55, 0x55, 0x11));
                    let title = if room.id == g.default_chat_id { t!("Home|channel") } else { &room.name };
                    let words = s::cut(ui.painter(), title, s::font_light(16.0), GREY, name.width() - 24.0);
                    s::galley(ui.painter(), name.left_center() + vec2(12.0, 0.0), Align::Min, words, GREY);
                    let wide = ui.available_width();
                    if let Some(level) = wide_list(ui, room.id, wide, &own, room.desktop_notification_level) {
                        change(GroupChange::Notify { chat_id: Some(room.id), level });
                    }
                });
            }
        });
    }
    s::gap(ui, 34.0);
    let page = t!("Settings");
    let leads = text_with_link(ui, &t!("Other notifications are set in {page}", page = page), page, s::font_light(14.0), GREY);
    if leads {
        ui.data_mut(|d| d.insert_temp(wants_settings(), true));
        ui.ctx().request_repaint_of(egui::ViewportId::ROOT);
    }
    s::gap(ui, 1.0);
    s::button_sized(ui, t!("Close"), Look::Blue, 32.0, 14.0, ui.available_width()).clicked() || leads
}

/// A drop list as wide as a field and as high. Returns another choice than `now`.
fn wide_list(ui: &mut Ui, id: impl std::hash::Hash + std::fmt::Debug, width: f32, options: &[(i32, &str)], now: i32) -> Option<i32> {
    let (rect, _) = ui.allocate_exact_size(vec2(width, 42.0), Sense::hover());
    let resp = ui.interact(rect, ui.scope_id().with(("wide-list", id)), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
    let shown = options.iter().find(|o| o.0 == now).map_or("", |o| o.1);
    resp.widget_info(|| WidgetInfo::labeled(Role::ComboBox, true, shown));
    let fill = if resp.hovered() { Color32::from_rgba_unmultiplied(0x43, 0x49, 0x53, 0x99) } else { Color32::from_rgba_unmultiplied(0x3b, 0x3f, 0x48, 0x80) };
    ui.painter().rect_filled(rect, 3, fill);
    // The choice that changes nothing is faint.
    let color = if now == 0 { s::TEXT.gamma_multiply(0.5) } else { s::TEXT };
    let format = egui::TextFormat { italics: now == 0, ..egui::TextFormat::simple(s::font_light(16.0), color) };
    let words = s::cut_job(ui.painter(), egui::text::LayoutJob::single_section(shown.to_owned(), format), rect.width() - 48.0);
    s::galley(ui.painter(), rect.left_center() + vec2(12.0, 0.0), Align::Min, words, color);
    s::arrow_down(ui.painter(), rect.right_center() - vec2(16.0, -2.0), s::BLUE);
    s::focus(ui, &resp, rect, 3);
    let mut picked = None;
    s::drop_list(&resp, s::List::SETTINGS, |ui| {
        for &(option, label) in options {
            if s::drop_row(ui, s::List::SETTINGS, label, option == now).clicked() {
                picked = Some(option);
                ui.close();
            }
        }
    });
    picked.filter(|p| *p != now)
}

/// The first field of a dialog, which has the keyboard. True on Enter.
fn text_field(ui: &mut Ui, title: &str, value: &mut String) -> bool {
    let field = s::field(ui, title, value, false).with_edit_menu();
    w::autofocus(&field, true);
    entered(ui, &field)
}

fn entered(ui: &Ui, field: &egui::Response) -> bool {
    field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter))
}

/// Sends what was changed in the settings of a group chat. A chat without a
/// name is saved by giving it one.
fn save(client: &impl Sender, g: &ChatGroup, may_rename: bool, name: &str, tagline: &str, unread_muted: bool) {
    if !name.is_empty() && name != g.name {
        if !g.is_saved() {
            client.send(Command::SaveChatGroup { group_id: g.id, name: name.to_owned() });
        } else if may_rename {
            client.send(Command::RenameChatGroup { group_id: g.id, name: name.to_owned() });
        }
    }
    if may_rename && tagline != g.tagline {
        client.send(Command::SetChatGroupTagline { group_id: g.id, tagline: tagline.to_owned() });
    }
    if unread_muted != g.unread_muted {
        client.send(mute(g, unread_muted));
    }
}

/// A line of text with buttons after it. Returns the button that was clicked.
fn row(ui: &mut Ui, text: &str, buttons: &[&str]) -> Option<usize> {
    let mut clicked = None;
    ui.allocate_ui_with_layout(egui::vec2(ui.available_width(), 28.0), egui::Layout::right_to_left(egui::Align::Center), |ui| {
        for (n, label) in buttons.iter().enumerate().rev() {
            if s::button_sized(ui, label, Look::Grey, 28.0, 13.0, 0.0).clicked() {
                clicked = Some(n);
            }
        }
        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| ui.add(egui::Label::new(w::text(text, 13.0, s::TEXT)).truncate()));
    });
    clicked
}

fn links(ui: &mut Ui, state: &Steam, client: &impl Sender, group_id: GroupChatId) {
    s::field_title(ui, t!("Invite links"));
    match state.group_invite_links.get(&group_id) {
        None => s::dialog_text(ui, t!("Loading...")),
        Some(Err(e)) => s::dialog_text(ui, e),
        Some(Ok(links)) if links.is_empty() => _ = ui.label(w::text(t!("No active invite links."), 13.0, s::TEXT_DIM)),
        Some(Ok(links)) => {
            for link in links.iter().take(MOST) {
                let url = GroupInviteRef::link_url(&link.code);
                match row(ui, &url, &[t!("Copy link"), t!("Delete|steam")]) {
                    Some(0) => ui.ctx().copy_text(url),
                    Some(_) => client.send(Command::DeleteGroupInviteLink { group_id, code: link.code.clone() }),
                    None => {}
                }
            }
        }
    }
    if s::button(ui, t!("Create Invite Link"), Look::Grey).clicked() {
        client.send(Command::CreateGroupInviteLink { group_id, chat_id: None, seconds_valid: 86_400 });
    }
}

fn bans(ui: &mut Ui, state: &Steam, client: &impl Sender, group_id: GroupChatId) {
    let Some(Ok(bans)) = state.group_bans.get(&group_id) else { return };
    if bans.is_empty() {
        return;
    }
    s::field_title(ui, t!("Banned users"));
    for ban in bans.iter().take(MOST) {
        if row(ui, &person(state, ban.steam_id), &[t!("Unban")]).is_some() {
            client.send(Command::BanGroupMember { group_id, steam_id: ban.steam_id, ban: false });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Event, PointerButton, Pos2, Rect, vec2};
    use model::{Persona, Relationship};
    use std::cell::RefCell;

    #[derive(Default)]
    struct Sent(RefCell<Vec<String>>);

    impl Sender for Sent {
        fn send(&self, cmd: Command) {
            self.0.borrow_mut().push(format!("{cmd:?}"));
        }
    }

    fn steam() -> Steam {
        let mut state = Steam { steam_id: 1, ..Default::default() };
        for (id, name, nickname) in [(2, "Wren", None), (3, "Pixel", Some("Pix".to_owned()))] {
            state.friends.insert(id, Relationship::Friend);
            state.personas.insert(id, Persona { steam_id: id, name: name.into(), nickname, ..Default::default() });
        }
        let room = |id, name: &str| model::ChatRoomChannel { id, name: name.into(), sort_order: id as u32, ..Default::default() };
        let rooms = vec![room(4, "Home"), room(5, "raids")];
        state.chat_groups.insert(8, ChatGroup { id: 8, name: "Raiders".into(), rooms: rooms.clone(), default_chat_id: 4, ..Default::default() });
        state.chat_groups.insert(9, ChatGroup { id: 9, name: "Quiet".into(), rooms, desktop_notification_level: 1, ..Default::default() });
        // Muted in another look than Steam's.
        state.chat_groups.insert(6, ChatGroup { id: 6, name: "Hushed".into(), unread_muted: true, ..Default::default() });
        // The chat of a community group, with a voice channel that only Wren is in and one that I am in too.
        let voice = |id, name: &str, who: &[u32]| model::ChatRoomChannel { voice_allowed: true, members_in_voice: who.into(), ..room(id, name) };
        let rooms = vec![room(4, "General"), room(5, "raids"), voice(6, "Lobby", &[2]), voice(7, "Den", &[1, 2])];
        state.chat_groups.insert(5, ChatGroup { id: 5, name: "Fans".into(), clan_id: 3, rooms, default_chat_id: 4, ..Default::default() });
        state.chat_groups.insert(7, ChatGroup { id: 7, name: "Squad".into(), my_rank: 50, members: vec![model::ChatGroupMember { steam_id: 2, ..Default::default() }], ..Default::default() });
        state
    }

    /// Clicks these labels one after the other in a window `wide`. Returns what
    /// was sent and whether the dialog closed.
    fn click(modal: GroupModal, wide: f32, labels: &[&str]) -> (Vec<String>, bool) {
        let ctx = egui::Context::default();
        ui::install_fonts(&ctx);
        ui::Theme { widget_style: ui::WidgetStyle::Steam, ..ui::Theme::nevko() }.apply(&ctx);
        let (state, sent) = (steam(), Sent::default());
        let mut ui_state = GroupUiState::default();
        ui_state.modal = Some(modal);
        let mut time = 0.0;
        let mut frame = |events: Vec<Event>, ui_state: &mut GroupUiState| {
            time += 0.1;
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(wide, 700.0))), time: Some(time), events, ..Default::default() };
            let mut out = ctx.run_ui(input, |ui| assert!(show(ui.ctx(), &state, &sent, ui_state)));
            out.textures_delta.clear();
            super::super::settings_window::texts(&out.shapes)
        };
        frame(vec![], &mut ui_state);
        for label in labels {
            let texts = frame(vec![], &mut ui_state);
            assert!(texts.iter().filter(|t| !t.0.is_empty()).all(|t| t.1.right() <= wide), "{texts:?}");
            // The title can have the words of the button, which comes after it.
            let at = texts.iter().rev().find(|t| t.0 == *label).unwrap_or_else(|| panic!("no {label:?} in {texts:?}")).1.center();
            frame(vec![Event::PointerMoved(at)], &mut ui_state);
            for pressed in [true, false] {
                frame(vec![Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Default::default() }], &mut ui_state);
            }
        }
        drop(frame);
        (sent.0.take(), ui_state.modal.is_none())
    }

    #[test]
    fn a_new_chat_takes_the_friends_that_are_ticked() {
        let mut empty = GroupUiState::default();
        empty.open_create();
        let new = empty.modal.unwrap();
        assert_eq!(click(new.clone(), 372.0, &["Create chat"]), (vec![], false), "nobody and no name");
        assert_eq!(click(new.clone(), 372.0, &["Cancel"]), (vec![], true));
        assert_eq!(click(new, 372.0, &["Pixel (Pix)", "Invite Friends"]), (vec!["CreateChatGroup { name: None, invitees: [3] }".to_owned()], true));
        // Out of a chat with a friend, who is not in the list but in the group.
        assert_eq!(click(GroupModal::with_friend(3), 372.0, &["Wren", "Create chat"]).0, ["CreateChatGroup { name: None, invitees: [2, 3] }"]);
    }

    #[test]
    fn invitations_go_out_together_and_not_to_members() {
        let (sent, closed) = click(GroupModal::invite(7, Some(4)), 372.0, &["Pixel (Pix)", "Invite Friends"]);
        assert_eq!((&sent[..], closed), (&["InviteToChatGroup { group_id: 7, chat_id: Some(4), friend: 3 }".to_owned()][..], true));
        assert!(std::panic::catch_unwind(|| click(GroupModal::invite(7, None), 372.0, &["Wren"])).is_err(), "Wren is in the group");
    }

    #[test]
    fn questions_fit_in_the_narrowest_window() {
        let leave = GroupModal::ConfirmLeave { group_id: 7, name: "Squad".into() };
        assert_eq!(click(leave.clone(), 226.0, &["Cancel"]), (vec![], true));
        assert_eq!(click(leave, 226.0, &["Leave Group Chat"]), (vec!["LeaveChatGroup { group_id: 7 }".to_owned()], true));
        // Who leaves the chat of a community group can come back without an invitation.
        let short = "Leave the group chat 'Fans'?";
        assert_eq!(click(GroupModal::ConfirmLeave { group_id: 5, name: "Fans".into() }, 700.0, &[short, "Leave Group Chat"]).0, ["LeaveChatGroup { group_id: 5 }"]);
        let ban = GroupModal::ConfirmBan { group_id: 7, steam_id: 2, name: "Wren".into() };
        assert_eq!(click(ban, 226.0, &["Ban"]).0, ["BanGroupMember { group_id: 7, steam_id: 2, ban: true }"]);
        let delete = GroupModal::ConfirmDelete { group_id: 7, chat_id: 4, message: (90, 1), name: "Wren".into() };
        assert_eq!(click(delete.clone(), 226.0, &["Cancel"]), (vec![], true));
        assert_eq!(click(delete, 226.0, &["Delete"]).0, ["DeleteGroupMessages { group_id: 7, chat_id: 4, messages: [(90, 1)] }"]);
        let channel = GroupModal::ConfirmDeleteChannel { group_id: 7, chat_id: 4 };
        assert_eq!(click(channel.clone(), 226.0, &["Cancel"]), (vec![], true));
        assert_eq!(click(channel, 226.0, &["Delete Channel"]).0, ["DeleteChatChannel { group_id: 7, chat_id: 4 }"]);
    }

    #[test]
    fn a_kick_lasts_as_long_as_was_chosen() {
        let kick = GroupModal::kick(7, 2, "Wren".into());
        assert_eq!(click(kick.clone(), 460.0, &["Kick"]).0, ["KickGroupMember { group_id: 7, steam_id: 2, expiration_secs: 3600 }"]);
        assert_eq!(click(kick, 460.0, &["An hour", "A week", "Kick"]).0, ["KickGroupMember { group_id: 7, steam_id: 2, expiration_secs: 604800 }"]);
    }

    #[test]
    fn notifications_have_a_level_for_each_channel() {
        let ask = GroupModal::Notifications { group_id: 8 };
        let change = |c: &str| format!("ChangeGroup {{ group_id: 8, change: {c} }}");
        assert_eq!(click(ask.clone(), 700.0, &["Every message", "None"]), (vec![change("Notify { chat_id: None, level: 1 }")], false), "each choice counts at once");
        // The first list of a channel is that of the second row: the one above it is the level of the group.
        assert_eq!(click(ask.clone(), 700.0, &["Don't override", "Direct @mentions only"]).0, [change("Notify { chat_id: Some(5), level: 2 }")]);
        assert_eq!(click(ask.clone(), 700.0, &["Close"]), (vec![], true));
        let quiet = GroupModal::Notifications { group_id: 9 };
        assert_eq!(click(quiet, 700.0, &["Show a mark as long as there are unread messages"]).0, ["ChangeGroup { group_id: 9, change: MarkUnread(false) }"]);
        // The home channel has Steam's name, and a voice channel is there while I am in it.
        click(GroupModal::Notifications { group_id: 5 }, 700.0, &["Home", "raids", "Den"]);
        for hidden in ["General", "Lobby"] {
            assert!(std::panic::catch_unwind(|| click(GroupModal::Notifications { group_id: 5 }, 700.0, &[hidden])).is_err(), "{hidden}");
        }
    }

    #[test]
    fn a_group_that_was_muted_can_be_heard_again() {
        let muted = GroupModal::Notifications { group_id: 6 };
        let change = |c: &str| format!("ChangeGroup {{ group_id: 6, change: {c} }}");
        assert_eq!(click(muted.clone(), 700.0, &["None", "Every message"]).0, [change("Notify { chat_id: None, level: 4 }")]);
        // The mark for unread messages alone does not make it loud.
        let mark = click(muted, 700.0, &["Show a mark as long as there are unread messages"]).0;
        assert_eq!(mark, [change("Notify { chat_id: None, level: 1 }"), change("MarkUnread(true)")]);
    }

    #[test]
    fn a_role_gets_a_name_first() {
        let role = GroupModal::CreateRole { group_id: 7, name: " Cooks ".into() };
        assert_eq!(click(role, 460.0, &["OK"]).0, ["ChangeGroup { group_id: 7, change: CreateRole { name: \"Cooks\" } }"]);
        assert_eq!(click(GroupModal::CreateRole { group_id: 7, name: String::new() }, 460.0, &["OK"]), (vec![], false));
        assert_eq!(click(GroupModal::Notice { title: "Error".into(), text: "No.".into() }, 460.0, &["OK"]), (vec![], true));
    }

    #[test]
    fn the_settings_send_only_what_was_changed() {
        let settings = |name: &str, tagline: &str, unread_muted| GroupModal::GroupSettings { group_id: 7, name: name.into(), tagline: tagline.into(), unread_muted, links_requested: true, bans_requested: true };
        assert_eq!(click(settings("Squad", "", false), 460.0, &["Save"]), (vec![], true));
        assert_eq!(click(settings(" Team ", "hi", true), 460.0, &["Save"]).0, [
            "RenameChatGroup { group_id: 7, name: \"Team\" }", "SetChatGroupTagline { group_id: 7, tagline: \"hi\" }",
            "SetGroupNotificationPrefs { group_id: 7, unread_muted: true, desktop_level: Some(0) }",
        ]);
    }
}
