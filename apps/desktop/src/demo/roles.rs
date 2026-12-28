//! The group chats of the demo while somebody manages them: names, channels,
//! roles, links, invited and banned people.

use client::{Command, Event};
use model::{ChatGroup, ChatRole, ChatRoleActions, ChatRoomChannel, GroupBanInfo, GroupChange, GroupChatId, GroupInviteLink, GroupInvited, SteamId};
use std::collections::HashMap;

/// The role of everybody, as Steam gives it to a new group.
const EVERYBODY: u64 = 1;

/// The roles of a group and what they may do.
pub fn roles(g: &mut ChatGroup) {
    let mut add = |role_id: u64, name: &str, rights: ChatRoleActions| {
        g.roles.push(ChatRole { role_id, name: name.into(), ordinal: g.roles.len() as u32 });
        g.role_actions.push(ChatRoleActions { role_id, ..rights });
    };
    let everybody = ChatRoleActions { can_chat: true, can_view_history: true, can_invite: true, ..Default::default() };
    add(2, "Captains", ChatRoleActions::all());
    add(3, "Referees", ChatRoleActions { can_kick: true, can_ban: true, can_mention_all: true, ..everybody.clone() });
    add(4, "Regulars", ChatRoleActions { can_mention_all: true, can_create_rename_delete_channel: true, ..everybody.clone() });
    add(EVERYBODY, "#ChatRoomRole_Member", everybody);
    g.default_role_id = EVERYBODY;
}

pub struct Groups {
    me: SteamId,
    groups: HashMap<GroupChatId, ChatGroup>,
    links: Vec<GroupInviteLink>,
    invited: Vec<GroupInvited>,
    bans: Vec<GroupBanInfo>,
    /// The next number of a channel, a role or a link.
    next: u64,
}

impl Groups {
    pub fn new(me: SteamId, initial: &[Event], now: u64) -> Self {
        let mut out = Self { me, groups: HashMap::new(), links: Vec::new(), invited: Vec::new(), bans: Vec::new(), next: 50 };
        for e in initial {
            match e {
                Event::ChatGroups(list) => out.groups = list.iter().map(|g| (g.id, g.clone())).collect(),
                Event::GroupInviteLinks { result: Ok(list), .. } => out.links.clone_from(list),
                _ => {}
            }
        }
        let friend = |n: u64| super::BASE + n;
        let hours = |n: u64| (now - n * 3600) as u32;
        out.invited = vec![GroupInvited { steam_id: friend(105), actor: me, time: hours(30) }, GroupInvited { steam_id: friend(121), actor: friend(100), time: hours(3) }];
        out.bans = vec![GroupBanInfo { steam_id: friend(122), actor: me, time_banned: hours(200), reason: String::new() }];
        out
    }

    fn next(&mut self) -> u64 {
        self.next += 1;
        self.next
    }

    pub fn answer(&mut self, cmd: &Command, now: u64) -> Vec<Event> {
        let id = match cmd {
            Command::LoadGroupInviteLinks { group_id } => return vec![Event::GroupInviteLinks { group_id: *group_id, result: Ok(self.links.clone()) }],
            Command::LoadGroupInvited { group_id } => return vec![Event::GroupInvited { group_id: *group_id, result: Ok(self.invited.clone()) }],
            Command::LoadGroupBanList { group_id } => return vec![Event::GroupBanList { group_id: *group_id, result: Ok(self.bans.clone()) }],
            Command::DeleteGroupInviteLink { group_id, code } => {
                self.links.retain(|l| l.code != *code);
                return vec![Event::GroupInviteLinks { group_id: *group_id, result: Ok(self.links.clone()) }];
            }
            Command::CreateGroupInviteLink { group_id, chat_id, seconds_valid } => {
                let expires = if *seconds_valid == 0 { 0 } else { now as u32 + seconds_valid };
                let code = format!("DEMO{}", self.next());
                self.links.push(GroupInviteLink { code: code.clone(), creator: self.me, expires, chat_id: chat_id.unwrap_or(0) });
                return vec![Event::GroupInviteLinks { group_id: *group_id, result: Ok(self.links.clone()) }, Event::GroupLinkMade { group_id: *group_id, result: Ok(code) }];
            }
            Command::SetGroupPicture { group_id, .. } => return vec![Event::GroupPictureSet { group_id: *group_id, result: Err("Attachments require a Steam connection.".into()) }],
            Command::LeaveChatGroup { group_id } => {
                self.groups.remove(group_id);
                return vec![Event::ChatGroupRemoved { group_id: *group_id, change: 2 }];
            }
            Command::KickGroupMember { group_id, .. }
            | Command::BanGroupMember { group_id, .. }
            | Command::ChangeGroup { group_id, .. }
            | Command::RenameChatGroup { group_id, .. }
            | Command::SaveChatGroup { group_id, .. }
            | Command::SetChatGroupTagline { group_id, .. }
            | Command::SetGroupNotificationPrefs { group_id, .. }
            | Command::CreateChatChannel { group_id, .. }
            | Command::RenameChatChannel { group_id, .. }
            | Command::DeleteChatChannel { group_id, .. } => *group_id,
            _ => return Vec::new(),
        };
        let number = self.next();
        let Some(g) = self.groups.get_mut(&id) else { return Vec::new() };
        let rooms = |g: &ChatGroup| vec![Event::GroupRoomsChanged { group_id: id, default_chat_id: g.default_chat_id, rooms: g.rooms.clone() }];
        match cmd {
            Command::RenameChatGroup { name, .. } | Command::SaveChatGroup { name, .. } => g.name.clone_from(name),
            Command::SetChatGroupTagline { tagline, .. } => g.tagline.clone_from(tagline),
            Command::CreateChatChannel { name, allow_voice, .. } => {
                let last = g.rooms.iter().map(|r| r.sort_order).max().unwrap_or(0);
                g.rooms.push(ChatRoomChannel { id: number, name: name.clone(), voice_allowed: *allow_voice, sort_order: last + 1, ..Default::default() });
                return rooms(g);
            }
            Command::RenameChatChannel { chat_id, name, .. } => {
                if let Some(r) = g.channel_mut(*chat_id) {
                    r.name.clone_from(name);
                }
                return rooms(g);
            }
            Command::DeleteChatChannel { chat_id, .. } => {
                g.rooms.retain(|r| r.id != *chat_id);
                return rooms(g);
            }
            Command::KickGroupMember { steam_id, .. } | Command::BanGroupMember { steam_id, ban: true, .. } => {
                let Some(at) = g.members.iter().position(|m| m.steam_id == *steam_id) else { return Vec::new() };
                let member = g.members.remove(at);
                let banned = matches!(cmd, Command::BanGroupMember { .. });
                if banned {
                    self.bans.push(GroupBanInfo { steam_id: *steam_id, actor: self.me, time_banned: now as u32, reason: String::new() });
                }
                // 3 kicked, 10 banned.
                return vec![Event::GroupMemberChanged { group_id: id, member, change: if banned { 10 } else { 3 } }, Event::GroupBanList { group_id: id, result: Ok(self.bans.clone()) }];
            }
            Command::BanGroupMember { steam_id, .. } => {
                self.bans.retain(|b| b.steam_id != *steam_id);
                return vec![Event::GroupBanList { group_id: id, result: Ok(self.bans.clone()) }];
            }
            Command::SetGroupNotificationPrefs { unread_muted, desktop_level, .. } => {
                g.unread_muted = *unread_muted;
                g.desktop_notification_level = desktop_level.unwrap_or(g.desktop_notification_level);
                return vec![Event::ChatGroups(self.groups.values().cloned().collect())];
            }
            Command::ChangeGroup { change, .. } => {
                if g.loses_last_manager(change) {
                    return vec![Event::GroupChanged { group_id: id, change: change.clone(), result: Err("The last one who can edit the roles keeps that.".into()) }];
                }
                match change {
                    GroupChange::CreateRole { name } => {
                        let last = g.roles.iter().map(|r| r.ordinal).max().unwrap_or(0);
                        g.roles.push(ChatRole { role_id: number, name: name.clone(), ordinal: last });
                        g.role_actions.push(ChatRoleActions { role_id: number, can_chat: true, can_view_history: true, ..Default::default() });
                        g.apply(&GroupChange::MoveRole { role: number, ordinal: last });
                    }
                    GroupChange::RevokeInvite { steam_id } => self.invited.retain(|i| i.steam_id != *steam_id),
                    _ => g.apply(change),
                }
                return vec![Event::GroupChanged { group_id: id, change: change.clone(), result: Ok(()) }, Event::GroupHeaderUpdated(g.clone())];
            }
            _ => {}
        }
        vec![Event::GroupHeaderUpdated(g.clone())]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use model::{ChatRight, account_to_steam_id};

    #[test]
    fn roles_change_in_the_demo() {
        let me = account_to_steam_id(5);
        let friend = account_to_steam_id(6);
        let mut g = ChatGroup { id: 7, owner_id: me, my_role_ids: vec![EVERYBODY], ..Default::default() };
        roles(&mut g);
        g.members = vec![model::ChatGroupMember { steam_id: friend, account_id: 6, state: 2, role_ids: vec![EVERYBODY], ..Default::default() }];
        let initial = [Event::ChatGroups(vec![g])];
        let mut demo = Groups::new(me, &initial, 1_800_000_000);
        let mut state = client::State { steam_id: me, ..Default::default() };
        initial.iter().for_each(|e| state.apply(e));
        let mut run = |change: GroupChange| {
            demo.answer(&Command::ChangeGroup { group_id: 7, change }, 1_800_000_000).iter().for_each(|e| state.apply(e));
            state.chat_groups[&7].clone()
        };
        let names = |g: &ChatGroup| g.sorted_roles().iter().map(|r| r.name.clone()).collect::<Vec<_>>();
        let g = run(GroupChange::CreateRole { name: "Cooks".into() });
        assert_eq!(names(&g), ["Captains", "Referees", "Regulars", "Cooks", "#ChatRoomRole_Member"]);
        let cooks = g.sorted_roles()[3].role_id;
        run(GroupChange::MoveRole { role: cooks, ordinal: 2 });
        run(GroupChange::SetRight { role: cooks, right: ChatRight::Kick, on: true });
        let g = run(GroupChange::GiveRole { steam_id: friend, role: cooks });
        assert_eq!(names(&g), ["Captains", "Referees", "Cooks", "Regulars", "#ChatRoomRole_Member"]);
        assert!(g.rights(cooks).unwrap().can_kick && g.members[0].role_ids.contains(&cooks));
        let g = run(GroupChange::DeleteRole { role: cooks });
        assert_eq!((g.roles.len(), &g.members[0].role_ids[..]), (4, &[EVERYBODY][..]));
    }
}
