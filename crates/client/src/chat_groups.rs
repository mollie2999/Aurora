//! Steam group chats (`ChatRoom` unified service): loading groups, channels,
//! members, history, invites, reactions, and moderation.
//!
//! The calls for roles, the order of channels and invitations, and the notion of
//! what a change does to the group ([`GroupChange`]) come from SteamInRust
//! e9668ec, d7bcba4 and 7e356d2 by madonchik123 (MIT).

use crate::{Event, Sink};
use model::{
    AppId, ChatGroup, ChatGroupMember, ChatRight, ChatRole, ChatRoleActions, ChatRoomChannel, ChatRoomId, GroupBanInfo, GroupChange, GroupChatId, GroupInviteInfo,
    GroupInviteLink, GroupInviteRef, GroupInvited, GroupMessage, GroupServerMessage, MessageReaction, Persona, PersonaState, SteamId, account_to_steam_id,
    steam_id_to_account,
};
use net::{Connection, emsg};
use prost::Message as _;
use proto::*;
use std::collections::{BTreeSet, HashSet};
use std::sync::{Arc, Mutex};

pub type ActiveGroups = Arc<Mutex<BTreeSet<GroupChatId>>>;

fn active_snapshot(active: &ActiveGroups, extra: Option<GroupChatId>) -> Vec<GroupChatId> {
    let mut guard = active.lock().unwrap();
    if let Some(id) = extra.filter(|id| *id != 0) {
        guard.insert(id);
    }
    guard.iter().copied().collect()
}

fn replace_active(active: &ActiveGroups, ids: &[GroupChatId]) {
    let mut guard = active.lock().unwrap();
    guard.clear();
    guard.extend(ids.iter().copied().filter(|id| *id != 0));
}

fn remove_active(active: &ActiveGroups, id: GroupChatId) {
    active.lock().unwrap().remove(&id);
}

const PERSONA_FLAGS: u32 = 1 | 2 | 4 | 8 | 16 | 64 | 128 | 256 | 512 | 4096;

fn is_trusted_steam_avatar_url(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.contains('\\') || trimmed.chars().any(|c| c.is_control()) {
        return None;
    }
    let parsed = reqwest::Url::parse(trimmed).ok()?;
    if parsed.scheme() != "https" || !parsed.username().is_empty() || parsed.password().is_some() {
        return None;
    }
    let host = parsed.host_str()?.trim_end_matches('.').to_ascii_lowercase();
    let trusted = matches!(
        host.as_str(),
        "steamusercontent-a.akamaihd.net"
            | "steamuserimages-a.akamaihd.net"
            | "steamcdn-a.akamaihd.net"
            | "media.steampowered.com"
            | "avatars.akamai.steamstatic.com"
            | "avatars.fastly.steamstatic.com"
            | "avatars.steamstatic.com"
    ) || host.ends_with(".steamusercontent.com")
        || host.ends_with(".steamstatic.com");
    trusted.then(|| parsed.into())
}

/// Avatar URL for a group chat: validated Steam UGC upload, chaticon SHA, or associated app header.
pub fn avatar_url(avatar_sha: &[u8], ugc_url: &str, app_id: AppId) -> Option<String> {
    if let Some(url) = is_trusted_steam_avatar_url(ugc_url) {
        return Some(url);
    }
    if let Some(url) = model::art::group_chat_avatar(avatar_sha) {
        return Some(url);
    }
    (app_id != 0).then(|| model::art::header(app_id))
}

pub fn role_actions_from_proto(a: &CChatRoleActions) -> ChatRoleActions {
    ChatRoleActions {
        role_id: a.role_id(),
        can_create_rename_delete_channel: a.can_create_rename_delete_channel(),
        can_kick: a.can_kick(),
        can_ban: a.can_ban(),
        can_invite: a.can_invite(),
        can_change_tagline_avatar_name: a.can_change_tagline_avatar_name(),
        can_chat: a.can_chat(),
        can_view_history: a.can_view_history(),
        can_change_group_roles: a.can_change_group_roles(),
        can_change_user_roles: a.can_change_user_roles(),
        can_mention_all: a.can_mention_all(),
        can_set_watching_broadcast: a.can_set_watching_broadcast(),
    }
}

pub fn channel_from_proto(r: &CChatRoomState, user: Option<&CUserChatRoomState>) -> ChatRoomChannel {
    ChatRoomChannel {
        id: r.chat_id(),
        name: if r.chat_name().trim().is_empty() { "General".into() } else { r.chat_name().to_string() },
        voice_allowed: r.voice_allowed(),
        members_in_voice: r.members_in_voice.clone(),
        sort_order: r.sort_order(),
        time_last_message: r.time_last_message(),
        last_message: r.last_message().to_string(),
        accountid_last_message: r.accountid_last_message(),
        time_last_ack: user.map(|u| u.time_last_ack()).unwrap_or(0),
        time_first_unread: user.map(|u| u.time_first_unread()).unwrap_or(0),
        time_last_mention: user.map(|u| u.time_last_mention()).unwrap_or(0),
        unread_muted: user.is_some_and(|u| u.unread_indicator_muted()),
        desktop_notification_level: user.map_or(0, |u| u.desktop_notification_level().into()),
        unread: 0,
    }
}

pub fn member_from_proto(m: &CChatRoomMember) -> ChatGroupMember {
    ChatGroupMember {
        steam_id: account_to_steam_id(m.accountid()),
        account_id: m.accountid(),
        rank: m.rank().into(),
        state: m.state().into(),
        time_kick_expire: m.time_kick_expire(),
        role_ids: m.role_ids.clone(),
    }
}

pub fn group_from_summary(summary: &CChatRoomGetChatRoomGroupSummaryResponse, user: Option<&CUserChatRoomGroupState>) -> ChatGroup {
    let mut rooms: Vec<ChatRoomChannel> = summary
        .chat_rooms
        .iter()
        .map(|r| {
            let u = user.and_then(|us| us.user_chat_room_state.iter().find(|x| x.chat_id() == r.chat_id()));
            channel_from_proto(r, u)
        })
        .collect();
    rooms.sort_by_key(|r| (r.sort_order, r.id));

    ChatGroup {
        id: summary.chat_group_id(),
        name: summary.chat_group_name().to_string(),
        tagline: summary.chat_group_tagline().to_string(),
        avatar_url: avatar_url(summary.chat_group_avatar_sha(), summary.avatar_ugc_url(), summary.appid()),
        owner_id: (summary.accountid_owner() != 0).then(|| account_to_steam_id(summary.accountid_owner())).unwrap_or(0),
        clan_id: summary.clanid(),
        app_id: summary.appid(),
        default_chat_id: summary.default_chat_id(),
        rooms,
        members: Vec::new(),
        top_members: summary.top_members.iter().copied().map(account_to_steam_id).collect(),
        active_member_count: summary.active_member_count(),
        active_voice_member_count: summary.active_voice_member_count(),
        my_rank: summary.rank().into(),
        my_role_ids: summary.role_ids.clone(),
        roles: Vec::new(),
        role_actions: summary.role_actions.iter().map(role_actions_from_proto).collect(),
        default_role_id: summary.default_role_id(),
        time_joined: user.map(|u| u.time_joined()).unwrap_or(0),
        time_last_group_ack: user.map(|u| u.time_last_group_ack()).unwrap_or(0),
        unread_muted: user.is_some_and(|u| u.unread_indicator_muted()),
        desktop_notification_level: user.map(|u| i32::from(u.desktop_notification_level())).unwrap_or(0),
        direct_messages_allowed: user.is_some_and(|u| u.direct_messages_allowed()),
        full_loaded: false,
        virtualized_members: false,
    }
}

pub fn apply_header(group: &mut ChatGroup, h: &CChatRoomGroupHeaderState) {
    if h.chat_group_id() != 0 {
        group.id = h.chat_group_id();
    }
    if !h.chat_name().trim().is_empty() {
        group.name = h.chat_name().to_string();
    }
    if !h.tagline().trim().is_empty() {
        group.tagline = h.tagline().to_string();
    }
    if h.clanid() != 0 {
        group.clan_id = h.clanid();
    }
    if h.appid() != 0 {
        group.app_id = h.appid();
    }
    if h.accountid_owner() != 0 {
        group.owner_id = account_to_steam_id(h.accountid_owner());
    }
    if let Some(url) = avatar_url(h.avatar_sha(), h.avatar_ugc_url(), group.app_id) {
        group.avatar_url = Some(url);
    }
    if h.default_role_id() != 0 {
        group.default_role_id = h.default_role_id();
    }
    if !h.roles.is_empty() {
        group.roles = h
            .roles
            .iter()
            .map(|r| ChatRole { role_id: r.role_id(), name: r.name().to_string(), ordinal: r.ordinal() })
            .collect();
        group.roles.sort_by_key(|r| r.ordinal);
    }
    if !h.role_actions.is_empty() {
        group.role_actions = h.role_actions.iter().map(role_actions_from_proto).collect();
    }
}

pub fn apply_rooms(group: &mut ChatGroup, default_chat_id: ChatRoomId, rooms: &[CChatRoomState]) {
    let old = std::mem::take(&mut group.rooms);
    let mut next: Vec<ChatRoomChannel> = rooms
        .iter()
        .map(|r| {
            let mut ch = channel_from_proto(r, None);
            if let Some(prev) = old.iter().find(|p| p.id == ch.id) {
                if r.chat_name().trim().is_empty() && !prev.name.trim().is_empty() {
                    ch.name = prev.name.clone();
                }
                ch.time_last_ack = prev.time_last_ack;
                ch.time_first_unread = prev.time_first_unread;
                ch.time_last_mention = prev.time_last_mention;
                ch.unread_muted = prev.unread_muted;
                ch.desktop_notification_level = prev.desktop_notification_level;
                ch.unread = prev.unread;
            }
            ch
        })
        .collect();
    next.sort_by_key(|r| (r.sort_order, r.id));
    group.rooms = next;
    if default_chat_id != 0 {
        group.default_chat_id = default_chat_id;
    }
    group.active_voice_member_count = group.rooms.iter().map(|r| r.members_in_voice.len() as u32).sum();
}

pub fn apply_group_state(group: &mut ChatGroup, state: &CChatRoomGroupState, user: Option<&CUserChatRoomGroupState>, me: SteamId) {
    if let Some(h) = &state.header_state {
        apply_header(group, h);
    }
    apply_rooms(group, state.default_chat_id(), &state.chat_rooms);
    if !state.members.is_empty() {
        let joined: Vec<ChatGroupMember> = state
            .members
            .iter()
            .filter(|m| matches!(m.state(), EChatRoomJoinState::KEChatRoomJoinStateJoined | EChatRoomJoinState::KEChatRoomJoinStateDefault))
            .map(member_from_proto)
            .collect();
        group.active_member_count = group.active_member_count.max(joined.len() as u32);
        if let Some(mine) = joined.iter().find(|m| m.steam_id == me) {
            group.my_rank = mine.rank;
            group.my_role_ids = mine.role_ids.clone();
        }
        group.members = joined;
    }
    if let Some(u) = user {
        group.time_joined = u.time_joined();
        group.time_last_group_ack = u.time_last_group_ack();
        group.unread_muted = u.unread_indicator_muted();
        group.desktop_notification_level = u.desktop_notification_level().into();
        group.direct_messages_allowed = u.direct_messages_allowed();
        for us in &u.user_chat_room_state {
            if let Some(ch) = group.channel_mut(us.chat_id()) {
                ch.time_last_ack = us.time_last_ack();
                ch.time_first_unread = us.time_first_unread();
                ch.time_last_mention = us.time_last_mention();
                ch.unread_muted = us.unread_indicator_muted();
                ch.desktop_notification_level = us.desktop_notification_level().into();
            }
        }
    }
    group.full_loaded = true;
}

pub fn message_from_history(group_id: GroupChatId, chat_id: ChatRoomId, m: &c_chat_room_get_message_history_response::ChatMessage) -> GroupMessage {
    let parsed = model::chat::parse_message(m.message());
    let server_msg = m
        .server_message
        .as_ref()
        .filter(|s| s.message() != EChatRoomServerMessage::KEChatRoomServerMsgInvalid)
        .map(|s| GroupServerMessage {
            kind: s.message().into(),
            string_param: s.string_param().to_string(),
            account_id_param: s.accountid_param(),
        });
    GroupMessage {
        group_id,
        chat_id,
        from: account_to_steam_id(m.sender()),
        text: parsed.text,
        raw: m.message().to_string(),
        time: m.server_timestamp() as u64,
        ordinal: m.ordinal(),
        invite: parsed.invite,
        group_invite: parsed.group_invite,
        deleted: m.deleted(),
        server_msg,
        reactions: m
            .reactions
            .iter()
            .map(|r| MessageReaction {
                reaction_type: r.reaction_type().into(),
                reaction: r.reaction().to_string(),
                count: r.num_reactors(),
                reacted: r.has_user_reacted(),
            })
            .collect(),
        mentioned_me: false,
        named_me: false,
        media: parsed.media,
    }
}

pub fn message_from_notification(me: SteamId, n: &CChatRoomIncomingChatMessageNotification) -> GroupMessage {
    let raw = if n.message().is_empty() { n.message_no_bbcode() } else { n.message() };
    let parsed = model::chat::parse_message(raw);
    let text = if parsed.text.is_empty() && parsed.invite.is_none() && parsed.group_invite.is_none() && parsed.media.is_empty() {
        n.message_no_bbcode().to_string()
    } else {
        parsed.text
    };
    let me_acct = steam_id_to_account(me);
    let named_me = n.mentions.as_ref().is_some_and(|m| m.mention_accountids.contains(&me_acct));
    let mentioned_me = named_me || n.mentions.as_ref().is_some_and(|m| m.mention_all() || m.mention_here());
    let server_msg = n
        .server_message
        .as_ref()
        .filter(|s| s.message() != EChatRoomServerMessage::KEChatRoomServerMsgInvalid)
        .map(|s| GroupServerMessage {
            kind: s.message().into(),
            string_param: s.string_param().to_string(),
            account_id_param: s.accountid_param(),
        });
    GroupMessage {
        group_id: n.chat_group_id(),
        chat_id: n.chat_id(),
        from: n.steamid_sender(),
        text,
        raw: n.message().to_string(),
        time: n.timestamp() as u64,
        ordinal: n.ordinal(),
        invite: parsed.invite,
        group_invite: parsed.group_invite,
        deleted: false,
        server_msg,
        reactions: Vec::new(),
        mentioned_me,
        named_me,
        media: parsed.media,
    }
}

pub fn persona_from_proto(f: &c_msg_client_persona_state::Friend) -> Persona {
    let id = f.friendid();
    let hex = |b: &[u8]| b.iter().map(|x| format!("{x:02x}")).collect::<String>();
    let mut game_app_id = f.game_played_app_id.filter(|g| *g != 0);
    if game_app_id.is_none() {
        if let Some(gid) = f.gameid.filter(|g| *g != 0) {
            let app = (gid & 0xFF_FFFF) as AppId;
            game_app_id = (app != 0 && (gid >> 56) == 0).then_some(app);
        }
    }
    Persona {
        steam_id: id,
        name: f.player_name.clone().unwrap_or_default(),
        state: f.persona_state.map(PersonaState::from_u32).unwrap_or_default(),
        game_app_id,
        game_name: f.game_name.clone().filter(|s| !s.is_empty()),
        rich_status: f.rich_presence.iter().find(|kv| kv.key() == "status").map(|kv| kv.value().trim().to_string()).filter(|s| !s.is_empty() && !s.starts_with('#')),
        connect: f.rich_presence.iter().find(|kv| kv.key() == "connect").map(|kv| kv.value().trim().to_string()).filter(|c| !c.is_empty()),
        server: match (f.game_server_ip.unwrap_or(0), f.game_server_port.unwrap_or(0)) {
            (ip, port) if ip != 0 && port != 0 => Some(format!("{}:{port}", std::net::Ipv4Addr::from(ip))),
            _ => None,
        },
        lobby: f.game_lobby_id.filter(|l| *l != 0),
        broadcasting: f.broadcast_id.is_some_and(|b| b != 0),
        nickname: None,
        avatar_hash: f.avatar_hash.as_deref().map(hex),
        last_logoff: f.last_logoff.map(|t| t as u64),
    }
}

pub fn request_personas(conn: &Connection, me: SteamId, ids: impl IntoIterator<Item = SteamId>) {
    let mut list: Vec<SteamId> = ids.into_iter().filter(|id| *id != 0 && *id != me).collect();
    list.sort_unstable();
    list.dedup();
    for chunk in list.chunks(100) {
        let _ = conn.send(
            emsg::CLIENT_REQUEST_FRIEND_DATA,
            &CMsgClientRequestFriendData {
                persona_state_requested: Some(PERSONA_FLAGS),
                friends: chunk.to_vec(),
            },
        );
    }
}

pub fn load_my_groups(conn: Connection, me: SteamId, active: ActiveGroups, sink: Sink) {
    tokio::spawn(async move {
        let r: Result<CChatRoomGetMyChatRoomGroupsResponse, _> = conn
            .call("ChatRoom.GetMyChatRoomGroups#1", &CChatRoomGetMyChatRoomGroupsRequest::default())
            .await;
        match r {
            Ok(r) => {
                let mut groups = Vec::with_capacity(r.chat_room_groups.len());
                let mut need_personas = HashSet::new();
                for pair in &r.chat_room_groups {
                    let Some(summary) = &pair.group_summary else { continue };
                    let g = group_from_summary(summary, pair.user_chat_group_state.as_ref());
                    need_personas.extend(g.top_members.iter().copied());
                    for ch in &g.rooms {
                        if ch.accountid_last_message != 0 {
                            need_personas.insert(account_to_steam_id(ch.accountid_last_message));
                        }
                    }
                    groups.push(g);
                }
                let ids: Vec<u64> = groups.iter().map(|g| g.id).collect();
                replace_active(&active, &ids);
                sink(Event::ChatGroups(groups));
                request_personas(&conn, me, need_personas);
                // Subscribe to live notifications across all joined groups.
                if !ids.is_empty() {
                    activate_groups(conn, me, ids, Vec::new(), sink).await;
                }
            }
            Err(e) => tracing::warn!("load chat groups: {e}"),
        }
    });
}

pub async fn activate_groups(conn: Connection, me: SteamId, all_ids: Vec<u64>, data_ids: Vec<u64>, sink: Sink) {
    let req = CChatRoomSetSessionActiveChatRoomGroupsRequest {
        chat_group_ids: all_ids,
        chat_groups_data_requested: data_ids,
        virtualize_members_threshold: Some(100),
    };
    match conn.call::<_, CChatRoomSetSessionActiveChatRoomGroupsResponse>("ChatRoom.SetSessionActiveChatRoomGroups#1", &req).await {
        Ok(resp) => {
            let virtualized: HashSet<u64> = resp.virtualize_members_chat_group_ids.iter().copied().collect();
            let mut need_personas = HashSet::new();
            for st in &resp.chat_states {
                let gid = st.header_state.as_ref().map(|h| h.chat_group_id()).unwrap_or(0);
                if gid == 0 {
                    continue;
                }
                let mut g = ChatGroup { id: gid, virtualized_members: virtualized.contains(&gid), ..Default::default() };
                apply_group_state(&mut g, st, None, me);
                need_personas.extend(g.members.iter().map(|m| m.steam_id));
                sink(Event::ChatGroupUpdated(g));
            }
            for gid in &resp.virtualize_members_chat_group_ids {
                // Request the first 100 members of virtualized groups (ranked/online first).
                // Steam expects `client_changenumber >= 1` for an initial view update.
                let _ = conn.notify_service(
                    "ChatRoom.UpdateMemberListView#1",
                    &CChatRoomUpdateMemberListViewNotification {
                        chat_group_id: Some(*gid),
                        view_id: Some(*gid),
                        start: Some(0),
                        end: Some(100),
                        client_changenumber: Some(1),
                        ..Default::default()
                    },
                );
            }
            request_personas(&conn, me, need_personas);
        }
        Err(e) => tracing::debug!("SetSessionActiveChatRoomGroups: {e}"),
    }
}

pub fn load_group_state(conn: Connection, me: SteamId, group_id: GroupChatId, active: ActiveGroups, sink: Sink) {
    tokio::spawn(async move {
        let all_active = active_snapshot(&active, Some(group_id));
        activate_groups(conn, me, all_active, vec![group_id], sink).await;
    });
}

pub fn load_history(conn: Connection, me: SteamId, group_id: GroupChatId, chat_id: ChatRoomId, before: Option<(u32, u32)>, sink: Sink) {
    tokio::spawn(async move {
        let req = CChatRoomGetMessageHistoryRequest {
            chat_group_id: Some(group_id),
            chat_id: Some(chat_id),
            last_time: before.map(|(t, _)| t),
            last_ordinal: before.map(|(_, o)| o),
            max_count: Some(50),
            ..Default::default()
        };
        match conn.call::<_, CChatRoomGetMessageHistoryResponse>("ChatRoom.GetMessageHistory#1", &req).await {
            Ok(r) => {
                let mut messages: Vec<GroupMessage> = r.messages.iter().map(|m| message_from_history(group_id, chat_id, m)).collect();
                messages.sort_by_key(|m| (m.time, m.ordinal));
                let senders: Vec<SteamId> = messages.iter().map(|m| m.from).collect();
                sink(Event::GroupHistory {
                    group_id,
                    chat_id,
                    prepend: before.is_some(),
                    more: r.more_available(),
                    messages,
                });
                request_personas(&conn, me, senders);
            }
            Err(e) => tracing::warn!("group chat history: {e}"),
        }
    });
}

/// Sends `text`, which is markup, see [`Command::SendGroupMessage`](crate::Command::SendGroupMessage).
pub fn send_message(conn: Connection, me: SteamId, group_id: GroupChatId, chat_id: ChatRoomId, text: String, sink: Sink) {
    tokio::spawn(async move {
        let req = CChatRoomSendChatMessageRequest {
            chat_group_id: Some(group_id),
            chat_id: Some(chat_id),
            message: Some(text.clone()),
            echo_to_sender: Some(true),
        };
        match conn.call::<_, CChatRoomSendChatMessageResponse>("ChatRoom.SendChatMessage#1", &req).await {
            Ok(r) => {
                let raw = if r.modified_message().is_empty() { &text } else { r.modified_message() };
                let parsed = model::chat::parse_message(raw);
                sink(Event::GroupMessage(GroupMessage {
                    group_id,
                    chat_id,
                    from: me,
                    text: parsed.text,
                    raw: raw.to_string(),
                    time: r.server_timestamp() as u64,
                    ordinal: r.ordinal(),
                    invite: parsed.invite,
                    group_invite: parsed.group_invite,
                    deleted: false,
                    server_msg: None,
                    reactions: Vec::new(),
                    mentioned_me: false,
                    named_me: false,
                    media: parsed.media,
                }));
            }
            Err(e) => sink(Event::Error(format!("Message not sent: {}", why(e)))),
        }
    });
}

pub fn create_group(conn: Connection, me: SteamId, active: ActiveGroups, name: Option<String>, invitees: Vec<SteamId>, sink: Sink) {
    tokio::spawn(async move {
        let req = CChatRoomCreateChatRoomGroupRequest {
            name: name.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string),
            steamid_invitees: invitees,
            ..Default::default()
        };
        match conn.call::<_, CChatRoomCreateChatRoomGroupResponse>("ChatRoom.CreateChatRoomGroup#1", &req).await {
            Ok(r) => {
                let gid = r.chat_group_id();
                let mut g = ChatGroup { id: gid, ..Default::default() };
                if let Some(st) = &r.state {
                    apply_group_state(&mut g, st, r.user_chat_state.as_ref(), me);
                }
                if let Some(save_name) = name.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                    let _ = conn
                        .call::<_, CChatRoomSaveChatRoomGroupResponse>(
                            "ChatRoom.SaveChatRoomGroup#1",
                            &CChatRoomSaveChatRoomGroupRequest { chat_group_id: Some(gid), name: Some(save_name.to_string()) },
                        )
                        .await;
                    g.name = save_name.to_string();
                }
                let ids: Vec<SteamId> = g.members.iter().map(|m| m.steam_id).collect();
                sink(Event::ChatGroupUpdated(g));
                sink(Event::GroupJoined(gid));
                request_personas(&conn, me, ids);
                load_my_groups(conn, me, active, sink);
            }
            Err(e) => sink(Event::Error(format!("Couldn't create group chat: {}", why(e)))),
        }
    });
}

pub fn join_group(conn: Connection, me: SteamId, active: ActiveGroups, group_id: Option<GroupChatId>, chat_id: Option<ChatRoomId>, invite_code: Option<String>, sink: Sink) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut gid = group_id.unwrap_or(0);
        let mut cid = chat_id;
        if gid == 0 {
            if let Some(code) = &invite_code {
                match conn
                    .call::<_, CChatRoomGetInviteLinkInfoResponse>(
                        "ChatRoom.GetInviteLinkInfo#1",
                        &CChatRoomGetInviteLinkInfoRequest { invite_code: Some(code.clone()) },
                    )
                    .await
                {
                    Ok(info) => {
                        gid = info.group_summary.as_ref().map(|s| s.chat_group_id()).unwrap_or(0);
                        if cid.is_none() && info.chat_id() != 0 {
                            cid = Some(info.chat_id());
                        }
                    }
                    Err(e) => {
                        sink(Event::Error(format!("Invalid invite link: {e}")));
                        return;
                    }
                }
            }
        }
        if gid == 0 {
            sink(Event::Error("Missing group ID for invite".into()));
            return;
        }
        let req = CChatRoomJoinChatRoomGroupRequest {
            chat_group_id: Some(gid),
            invite_code,
            chat_id: cid,
        };
        match conn.call::<_, CChatRoomJoinChatRoomGroupResponse>("ChatRoom.JoinChatRoomGroup#1", &req).await {
            Ok(r) => {
                let mut g = ChatGroup { id: gid, ..Default::default() };
                if let Some(st) = &r.state {
                    apply_group_state(&mut g, st, r.user_chat_state.as_ref(), me);
                }
                let ids: Vec<SteamId> = g.members.iter().map(|m| m.steam_id).collect();
                sink(Event::ChatGroupUpdated(g));
                sink(Event::GroupJoined(gid));
                request_personas(&conn, me, ids);
                load_my_groups(conn, me, active, sink);
            }
            Err(e) => sink(Event::Error(format!("Couldn't join group chat: {}", why(e)))),
        }
    })
}

fn invite_info_from_summary(
    key: String,
    summary: Option<&CChatRoomGetChatRoomGroupSummaryResponse>,
    chat_id: ChatRoomId,
    banned: bool,
    kick_expires: u32,
    expires: u32,
    already_member: bool,
) -> GroupInviteInfo {
    let gid = summary.map(|s| s.chat_group_id()).unwrap_or(0);
    let raw_name = summary.map(|s| s.chat_group_name()).unwrap_or("");
    let name = if raw_name.trim().is_empty() { format!("Group #{gid}") } else { raw_name.to_string() };
    GroupInviteInfo {
        key,
        group_id: gid,
        chat_id,
        name,
        avatar_url: summary.and_then(|s| avatar_url(s.chat_group_avatar_sha(), s.avatar_ugc_url(), s.appid())),
        member_count: summary.map(|s| s.active_member_count()).unwrap_or(0),
        banned,
        kick_expires,
        expires,
        already_member,
    }
}

pub fn resolve_invite(conn: Connection, me: SteamId, invite: GroupInviteRef, sink: Sink) {
    tokio::spawn(async move {
        let key = invite.key();
        let result = match invite {
            GroupInviteRef::Link { code } => conn
                .call::<_, CChatRoomGetInviteLinkInfoResponse>(
                    "ChatRoom.GetInviteLinkInfo#1",
                    &CChatRoomGetInviteLinkInfoRequest { invite_code: Some(code) },
                )
                .await
                .map(|r| {
                    invite_info_from_summary(
                        key.clone(),
                        r.group_summary.as_ref(),
                        r.chat_id(),
                        r.banned(),
                        r.time_kick_expire(),
                        r.time_expires(),
                        r.user_chat_group_state.is_some(),
                    )
                })
                .map_err(|e| e.to_string()),
            GroupInviteRef::Direct { group_id, chat_id } => conn
                .call::<_, CChatRoomGetInviteInfoResponse>(
                    "ChatRoom.GetInviteInfo#1",
                    &CChatRoomGetInviteInfoRequest {
                        steamid_invitee: Some(me),
                        chat_group_id: Some(group_id),
                        chat_id: (chat_id != 0).then_some(chat_id),
                        invite_code: None,
                    },
                )
                .await
                .map(|r| {
                    invite_info_from_summary(
                        key.clone(),
                        r.group_summary.as_ref(),
                        chat_id,
                        r.banned(),
                        r.time_kick_expire(),
                        0,
                        false,
                    )
                })
                .map_err(|e| e.to_string()),
        };
        sink(Event::GroupInviteResolved { key, result });
    });
}

pub fn ack_message(conn: &Connection, group_id: GroupChatId, chat_id: ChatRoomId, timestamp: u32) {
    let _ = conn.notify_service(
        "ChatRoom.AckChatMessage#1",
        &CChatRoomAckChatMessageNotification {
            chat_group_id: Some(group_id),
            chat_id: Some(chat_id),
            timestamp: Some(timestamp),
        },
    );
}

pub fn invite_friend(conn: Connection, group_id: GroupChatId, chat_id: Option<ChatRoomId>, friend: SteamId, sink: Sink) {
    tokio::spawn(async move {
        let req = CChatRoomInviteFriendToChatRoomGroupRequest {
            chat_group_id: Some(group_id),
            steamid: Some(friend),
            chat_id,
            skip_friendsui_check: Some(true),
        };
        if let Err(e) = conn.call::<_, CChatRoomInviteFriendToChatRoomGroupResponse>("ChatRoom.InviteFriendToChatRoomGroup#1", &req).await {
            sink(Event::Error(format!("Couldn't invite friend to group: {}", why(e))));
        }
    });
}

pub fn leave_group(conn: Connection, active: ActiveGroups, group_id: GroupChatId, sink: Sink) {
    tokio::spawn(async move {
        let req = CChatRoomLeaveChatRoomGroupRequest { chat_group_id: Some(group_id) };
        match conn.call::<_, CChatRoomLeaveChatRoomGroupResponse>("ChatRoom.LeaveChatRoomGroup#1", &req).await {
            Ok(_) => {
                remove_active(&active, group_id);
                sink(Event::ChatGroupRemoved { group_id, change: 2 });
            }
            Err(e) => sink(Event::Error(format!("Couldn't leave group chat: {}", why(e)))),
        }
    });
}

pub fn save_group(conn: Connection, me: SteamId, active: ActiveGroups, group_id: GroupChatId, name: String, sink: Sink) {
    tokio::spawn(async move {
        let req = CChatRoomSaveChatRoomGroupRequest { chat_group_id: Some(group_id), name: Some(name) };
        match conn.call::<_, CChatRoomSaveChatRoomGroupResponse>("ChatRoom.SaveChatRoomGroup#1", &req).await {
            Ok(_) => load_group_state(conn, me, group_id, active, sink),
            Err(e) => sink(Event::Error(format!("Couldn't save group chat: {}", why(e)))),
        }
    });
}

pub fn rename_group(conn: Connection, me: SteamId, active: ActiveGroups, group_id: GroupChatId, name: String, sink: Sink) {
    tokio::spawn(async move {
        let req = CChatRoomRenameChatRoomGroupRequest { chat_group_id: Some(group_id), name: Some(name) };
        match conn.call::<_, CChatRoomRenameChatRoomGroupResponse>("ChatRoom.RenameChatRoomGroup#1", &req).await {
            Ok(_) => load_group_state(conn, me, group_id, active, sink),
            Err(e) => sink(Event::Error(format!("Couldn't rename group chat: {}", why(e)))),
        }
    });
}

pub fn set_tagline(conn: Connection, me: SteamId, active: ActiveGroups, group_id: GroupChatId, tagline: String, sink: Sink) {
    tokio::spawn(async move {
        let req = CChatRoomSetChatRoomGroupTaglineRequest { chat_group_id: Some(group_id), tagline: Some(tagline) };
        match conn.call::<_, CChatRoomSetChatRoomGroupTaglineResponse>("ChatRoom.SetChatRoomGroupTagline#1", &req).await {
            Ok(_) => load_group_state(conn, me, group_id, active, sink),
            Err(e) => sink(Event::Error(format!("Couldn't update group tagline: {}", why(e)))),
        }
    });
}

pub fn create_channel(conn: Connection, me: SteamId, active: ActiveGroups, group_id: GroupChatId, name: String, allow_voice: bool, sink: Sink) {
    tokio::spawn(async move {
        let req = CChatRoomCreateChatRoomRequest { chat_group_id: Some(group_id), name: Some(name), allow_voice: Some(allow_voice) };
        match conn.call::<_, CChatRoomCreateChatRoomResponse>("ChatRoom.CreateChatRoom#1", &req).await {
            Ok(_) => load_group_state(conn, me, group_id, active, sink),
            Err(e) => sink(Event::Error(format!("Couldn't create channel: {}", why(e)))),
        }
    });
}

pub fn rename_channel(conn: Connection, me: SteamId, active: ActiveGroups, group_id: GroupChatId, chat_id: ChatRoomId, name: String, sink: Sink) {
    tokio::spawn(async move {
        let req = CChatRoomRenameChatRoomRequest { chat_group_id: Some(group_id), chat_id: Some(chat_id), name: Some(name) };
        match conn.call::<_, CChatRoomRenameChatRoomResponse>("ChatRoom.RenameChatRoom#1", &req).await {
            Ok(_) => load_group_state(conn, me, group_id, active, sink),
            Err(e) => sink(Event::Error(format!("Couldn't rename channel: {}", why(e)))),
        }
    });
}

pub fn delete_channel(conn: Connection, me: SteamId, active: ActiveGroups, group_id: GroupChatId, chat_id: ChatRoomId, sink: Sink) {
    tokio::spawn(async move {
        let req = CChatRoomDeleteChatRoomRequest { chat_group_id: Some(group_id), chat_id: Some(chat_id) };
        match conn.call::<_, CChatRoomDeleteChatRoomResponse>("ChatRoom.DeleteChatRoom#1", &req).await {
            Ok(_) => load_group_state(conn, me, group_id, active, sink),
            Err(e) => sink(Event::Error(format!("Couldn't delete channel: {}", why(e)))),
        }
    });
}

/// Makes a link and tells its code, after the list that has it.
pub fn create_invite_link(conn: Connection, group_id: GroupChatId, chat_id: Option<ChatRoomId>, seconds_valid: u32, sink: Sink) {
    tokio::spawn(async move {
        let req = CChatRoomCreateInviteLinkRequest {
            chat_group_id: Some(group_id),
            seconds_valid: Some(seconds_valid),
            chat_id,
        };
        let result = conn.call::<_, CChatRoomCreateInviteLinkResponse>("ChatRoom.CreateInviteLink#1", &req).await;
        if result.is_ok() {
            _ = load_invite_links(conn, group_id, sink.clone()).await;
        }
        let result = result.map(|r| r.invite_code().to_owned()).map_err(|e| format!("Couldn't create invite link: {}", why(e)));
        sink(Event::GroupLinkMade { group_id, result });
    });
}

pub fn load_invite_links(conn: Connection, group_id: GroupChatId, sink: Sink) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let req = CChatRoomGetInviteLinksForGroupRequest { chat_group_id: Some(group_id) };
        let result = conn
            .call::<_, CChatRoomGetInviteLinksForGroupResponse>("ChatRoom.GetInviteLinksForGroup#1", &req)
            .await
            .map(|r| {
                r.invite_links
                    .iter()
                    .map(|l| GroupInviteLink {
                        code: l.invite_code().to_string(),
                        creator: l.steamid_creator(),
                        expires: l.time_expires(),
                        chat_id: l.chat_id(),
                    })
                    .collect()
            })
            .map_err(|e| e.to_string());
        sink(Event::GroupInviteLinks { group_id, result });
    })
}

pub fn delete_invite_link(conn: Connection, group_id: GroupChatId, code: String, sink: Sink) {
    tokio::spawn(async move {
        let req = CChatRoomDeleteInviteLinkRequest { chat_group_id: Some(group_id), invite_code: Some(code) };
        match conn.call::<_, CChatRoomDeleteInviteLinkResponse>("ChatRoom.DeleteInviteLink#1", &req).await {
            Ok(_) => _ = load_invite_links(conn, group_id, sink),
            Err(e) => sink(Event::Error(format!("Couldn't delete invite link: {}", why(e)))),
        }
    });
}

/// `seconds`: how long they stay out. Steam wants the time when that ends.
pub fn kick_member(conn: Connection, group_id: GroupChatId, steam_id: SteamId, seconds: i32, sink: Sink) {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i32);
    tokio::spawn(async move {
        let req = CChatRoomKickUserRequest {
            chat_group_id: Some(group_id),
            steamid: Some(steam_id),
            expiration: Some(now.saturating_add(seconds)),
        };
        if let Err(e) = conn.call::<_, CChatRoomKickUserResponse>("ChatRoom.KickUserFromGroup#1", &req).await {
            sink(Event::Error(format!("Couldn't kick member: {}", why(e))));
        }
    });
}

pub fn ban_member(conn: Connection, group_id: GroupChatId, steam_id: SteamId, ban: bool, sink: Sink) {
    tokio::spawn(async move {
        let req = CChatRoomSetUserBanStateRequest { chat_group_id: Some(group_id), steamid: Some(steam_id), ban_state: Some(ban) };
        match conn.call::<_, CChatRoomSetUserBanStateResponse>("ChatRoom.SetUserBanState#1", &req).await {
            Ok(_) => load_ban_list(conn, group_id, sink),
            Err(e) => sink(Event::Error(format!("Couldn't update ban state: {}", why(e)))),
        }
    });
}

pub fn load_ban_list(conn: Connection, group_id: GroupChatId, sink: Sink) {
    tokio::spawn(async move {
        let req = CChatRoomGetBanListRequest { chat_group_id: Some(group_id) };
        let result = conn
            .call::<_, CChatRoomGetBanListResponse>("ChatRoom.GetBanList#1", &req)
            .await
            .map(|r| {
                r.bans
                    .iter()
                    .map(|b| GroupBanInfo {
                        steam_id: account_to_steam_id(b.accountid()),
                        actor: account_to_steam_id(b.accountid_actor()),
                        time_banned: b.time_banned(),
                        reason: b.ban_reason().to_string(),
                    })
                    .collect()
            })
            .map_err(|e| e.to_string());
        sink(Event::GroupBanList { group_id, result });
    });
}

#[allow(clippy::too_many_arguments)]
pub fn update_reaction(
    conn: Connection,
    me: SteamId,
    group_id: GroupChatId,
    chat_id: ChatRoomId,
    timestamp: u32,
    ordinal: u32,
    reaction_type: i32,
    reaction: String,
    add: bool,
    sink: Sink,
) {
    tokio::spawn(async move {
        let req = CChatRoomUpdateMessageReactionRequest {
            chat_group_id: Some(group_id),
            chat_id: Some(chat_id),
            server_timestamp: Some(timestamp),
            ordinal: Some(ordinal),
            reaction_type: Some(reaction_type),
            reaction: Some(reaction.clone()),
            is_add: Some(add),
        };
        match conn.call::<_, CChatRoomUpdateMessageReactionResponse>("ChatRoom.UpdateMessageReaction#1", &req).await {
            Ok(_) => sink(Event::GroupMessageReaction {
                group_id,
                chat_id,
                timestamp,
                ordinal,
                reaction_type,
                reaction,
                reactor: me,
                is_add: add,
            }),
            Err(e) => sink(Event::Error(format!("Couldn't update reaction: {}", why(e)))),
        }
    });
}

/// The most people that the card of a reaction names.
pub const NAMED: u32 = 3;

pub fn load_reactors(conn: Connection, me: SteamId, group_id: GroupChatId, reaction: crate::GroupReaction, reaction_type: i32, sink: Sink) {
    tokio::spawn(async move {
        let req = CChatRoomGetMessageReactionReactorsRequest {
            chat_group_id: Some(group_id),
            chat_id: Some(reaction.chat_id),
            server_timestamp: Some(reaction.message.0),
            ordinal: Some(reaction.message.1),
            reaction_type: Some(reaction_type),
            reaction: Some(reaction.reaction.clone()),
            limit: Some(NAMED),
        };
        match conn.call::<_, CChatRoomGetMessageReactionReactorsResponse>("ChatRoom.GetMessageReactionReactors#1", &req).await {
            Ok(r) => {
                let people: Vec<SteamId> = r.reactors.into_iter().map(model::account_to_steam_id).collect();
                request_personas(&conn, me, people.iter().copied());
                sink(Event::Reactors { reaction, people });
            }
            // The card tells how many they are.
            Err(e) => tracing::debug!("who reacted: {e}"),
        }
    });
}

pub fn delete_messages(conn: Connection, group_id: GroupChatId, chat_id: ChatRoomId, messages: Vec<(u32, u32)>, sink: Sink) {
    tokio::spawn(async move {
        let req = CChatRoomDeleteChatMessagesRequest {
            chat_group_id: Some(group_id),
            chat_id: Some(chat_id),
            messages: messages
                .iter()
                .map(|&(t, o)| c_chat_room_delete_chat_messages_request::Message { server_timestamp: Some(t), ordinal: Some(o) })
                .collect(),
        };
        match conn.call::<_, CChatRoomDeleteChatMessagesResponse>("ChatRoom.DeleteChatMessages#1", &req).await {
            Ok(_) => sink(Event::GroupMessageDeleted { group_id, chat_id, messages }),
            Err(e) => sink(Event::Error(format!("Couldn't delete messages: {}", why(e)))),
        }
    });
}

pub fn set_preferences(conn: Connection, me: SteamId, active: ActiveGroups, group_id: GroupChatId, unread_muted: bool, desktop_level: Option<i32>, sink: Sink) {
    tokio::spawn(async move {
        let req = CChatRoomSetUserChatGroupPreferencesRequest {
            chat_group_id: Some(group_id),
            chat_group_preferences: Some(c_chat_room_set_user_chat_group_preferences_request::ChatGroupPreferences {
                unread_indicator_muted: Some(unread_muted),
                desktop_notification_level: desktop_level,
                ..Default::default()
            }),
            ..Default::default()
        };
        if let Err(e) = conn.call::<_, CChatRoomSetUserChatGroupPreferencesResponse>("ChatRoom.SetUserChatGroupPreferences#1", &req).await {
            sink(Event::Error(format!("Couldn't save group notification settings: {}", why(e))));
        } else {
            load_my_groups(conn, me, active, sink);
        }
    });
}

/// Who was invited and has not answered.
pub fn load_invited(conn: Connection, me: SteamId, group_id: GroupChatId, sink: Sink) {
    tokio::spawn(async move {
        let req = CChatRoomGetInviteListRequest { chat_group_id: Some(group_id) };
        let result: Result<Vec<GroupInvited>, String> = conn
            .call::<_, CChatRoomGetInviteListResponse>("ChatRoom.GetInviteList#1", &req)
            .await
            .map(|r| r.invites.iter().map(|i| GroupInvited { steam_id: account_to_steam_id(i.accountid()), actor: account_to_steam_id(i.accountid_actor()), time: i.time_invited() }).collect())
            .map_err(|e| e.to_string());
        let people: Vec<SteamId> = result.iter().flatten().map(|i| i.steam_id).collect();
        sink(Event::GroupInvited { group_id, result });
        request_personas(&conn, me, people);
    });
}

/// The rights of the roles as Steam sent them, one block of bytes for each
/// role. A right that `proto` does not know is in there and goes back with it.
#[derive(Clone, PartialEq, prost::Message)]
struct RawState {
    #[prost(message, optional, tag = "1")]
    state: Option<RawGroup>,
}

#[derive(Clone, PartialEq, prost::Message)]
struct RawGroup {
    #[prost(message, optional, tag = "1")]
    header: Option<RawHeader>,
}

#[derive(Clone, PartialEq, prost::Message)]
struct RawHeader {
    #[prost(bytes = "vec", repeated, tag = "19")]
    role_actions: Vec<Vec<u8>>,
}

/// `CChatRoom_ReplaceRoleActions_Request` with such a block.
#[derive(Clone, PartialEq, prost::Message)]
struct RawReplace {
    #[prost(uint64, optional, tag = "1")]
    chat_group_id: Option<u64>,
    #[prost(uint64, optional, tag = "2")]
    role_id: Option<u64>,
    #[prost(bytes = "vec", optional, tag = "4")]
    actions: Option<Vec<u8>>,
}

/// The rights in `raw` with one of them set. Of a field that comes twice the
/// last one counts, so the new value goes behind the others.
fn with_right(mut raw: Vec<u8>, right: ChatRight, on: bool) -> Vec<u8> {
    let mut a = CChatRoleActions::default();
    let field = match right {
        ChatRight::Channels => &mut a.can_create_rename_delete_channel,
        ChatRight::Kick => &mut a.can_kick,
        ChatRight::Ban => &mut a.can_ban,
        ChatRight::Invite => &mut a.can_invite,
        ChatRight::Details => &mut a.can_change_tagline_avatar_name,
        ChatRight::Chat => &mut a.can_chat,
        ChatRight::EditRoles => &mut a.can_change_group_roles,
        ChatRight::AssignRoles => &mut a.can_change_user_roles,
        ChatRight::MentionAll => &mut a.can_mention_all,
        ChatRight::Broadcast => &mut a.can_set_watching_broadcast,
    };
    *field = Some(on);
    raw.extend(a.encode_to_vec());
    raw
}

/// Changes of roles go one after the other: each one reads what the one before
/// it wrote.
static ROLES: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Why Steam did not do something in a group chat. "Access denied" means
/// something else here than for a login, and 112 is an account that never bought anything.
fn why(e: net::Error) -> String {
    match e {
        net::Error::EResult(net::eresult::ACCESS_DENIED, _) => "You don't have the right to do that in this group chat.".into(),
        net::Error::EResult(112, _) => "Steam doesn't let limited accounts do that.".into(),
        e => e.to_string(),
    }
}

/// Why a change is not made.
const LAST_MANAGER: &str = "Nobody could edit the roles of this group chat any more. Give another member a role that can do it first.";

/// The group as it is now, and the rights of its roles in the form they came.
async fn read_roles(conn: &Connection, me: SteamId, group_id: GroupChatId) -> Result<(ChatGroup, Vec<Vec<u8>>), String> {
    let req = CChatRoomGetChatRoomGroupStateRequest { chat_group_id: Some(group_id) };
    let err = why;
    let answer = conn.call_packet("ChatRoom.GetChatRoomGroupState#1", &req).await.map_err(err)?;
    answer.check().map_err(err)?;
    let state = answer.body::<CChatRoomGetChatRoomGroupStateResponse>().map_err(err)?.state.ok_or("Steam didn't return the group chat.")?;
    let raw = answer.body::<RawState>().map_err(err)?.state.and_then(|s| s.header).unwrap_or_default().role_actions;
    let mut group = ChatGroup { id: group_id, ..Default::default() };
    apply_group_state(&mut group, &state, None, me);
    Ok((group, raw))
}

/// Makes `change` at Steam. What takes a right away is checked with the roles
/// as they are at that moment.
async fn change(conn: &Connection, me: SteamId, group_id: GroupChatId, change: &GroupChange) -> Result<(), String> {
    use c_chat_room_set_user_chat_group_preferences_request::{ChatGroupPreferences, ChatRoomPreferences};
    macro_rules! call {
        ($method:literal, $answer:ty, $req:expr) => {
            conn.call::<_, $answer>(concat!("ChatRoom.", $method, "#1"), &$req).await.map(|_| ()).map_err(why)
        };
    }
    let chat_group_id = Some(group_id);
    let one_by_one = match change {
        GroupChange::SetRight { .. } | GroupChange::TakeRole { .. } | GroupChange::DeleteRole { .. } => Some(ROLES.lock().await),
        _ => None,
    };
    let mut raw = Vec::new();
    if one_by_one.is_some() {
        let group;
        (group, raw) = read_roles(conn, me, group_id).await?;
        if group.loses_last_manager(change) {
            return Err(LAST_MANAGER.into());
        }
    }
    let preferences = |p: ChatGroupPreferences| CChatRoomSetUserChatGroupPreferencesRequest { chat_group_id, chat_group_preferences: Some(p), ..Default::default() };
    match change {
        GroupChange::CreateRole { name } => call!("CreateRole", CChatRoomCreateRoleResponse, CChatRoomCreateRoleRequest { chat_group_id, name: Some(name.clone()) }),
        GroupChange::RenameRole { role, name } => call!("RenameRole", CChatRoomRenameRoleResponse, CChatRoomRenameRoleRequest { chat_group_id, role_id: Some(*role), name: Some(name.clone()) }),
        GroupChange::DeleteRole { role } => call!("DeleteRole", CChatRoomDeleteRoleResponse, CChatRoomDeleteRoleRequest { chat_group_id, role_id: Some(*role) }),
        GroupChange::MoveRole { role, ordinal } => call!("ReorderRole", CChatRoomReorderRoleResponse, CChatRoomReorderRoleRequest { chat_group_id, role_id: Some(*role), ordinal: Some(*ordinal) }),
        GroupChange::SetRight { role, right, on } => {
            let old = raw.into_iter().find(|a| CChatRoleActions::decode(&a[..]).is_ok_and(|a| a.role_id() == *role)).ok_or("This role is gone.")?;
            call!("ReplaceRoleActions", CChatRoomReplaceRoleActionsResponse, RawReplace { chat_group_id, role_id: Some(*role), actions: Some(with_right(old, *right, *on)) })
        }
        GroupChange::GiveRole { steam_id, role } => call!("AddRoleToUser", CChatRoomAddRoleToUserResponse, CChatRoomAddRoleToUserRequest { chat_group_id, role_id: Some(*role), steamid: Some(*steam_id) }),
        GroupChange::TakeRole { steam_id, role } => {
            call!("DeleteRoleFromUser", CChatRoomDeleteRoleFromUserResponse, CChatRoomDeleteRoleFromUserRequest { chat_group_id, role_id: Some(*role), steamid: Some(*steam_id) })
        }
        GroupChange::MoveChannel { chat_id, after } => {
            call!("ReorderChatRoom", CChatRoomReorderChatRoomResponse, CChatRoomReorderChatRoomRequest { chat_group_id, chat_id: Some(*chat_id), move_after_chat_id: Some(*after) })
        }
        GroupChange::RevokeInvite { steam_id } => call!("RevokeInviteToGroup", CChatRoomRevokeInviteResponse, CChatRoomRevokeInviteRequest { chat_group_id, steamid: Some(*steam_id) }),
        GroupChange::Notify { chat_id: None, level } => call!(
            "SetUserChatGroupPreferences",
            CChatRoomSetUserChatGroupPreferencesResponse,
            preferences(ChatGroupPreferences { desktop_notification_level: Some(*level), unread_indicator_muted: (*level == 4).then_some(false), ..Default::default() })
        ),
        GroupChange::Notify { chat_id, level } => call!(
            "SetUserChatGroupPreferences",
            CChatRoomSetUserChatGroupPreferencesResponse,
            CChatRoomSetUserChatGroupPreferencesRequest {
                chat_group_id,
                chat_room_preferences: vec![ChatRoomPreferences { chat_id: *chat_id, desktop_notification_level: Some(*level), unread_indicator_muted: (*level == 4).then_some(false), ..Default::default() }],
                ..Default::default()
            }
        ),
        GroupChange::MarkUnread(on) => {
            call!("SetUserChatGroupPreferences", CChatRoomSetUserChatGroupPreferencesResponse, preferences(ChatGroupPreferences { unread_indicator_muted: Some(!on), ..Default::default() }))
        }
        GroupChange::AllowDirectMessages(on) => {
            call!("SetUserChatGroupPreferences", CChatRoomSetUserChatGroupPreferencesResponse, preferences(ChatGroupPreferences { direct_messages_allowed: Some(*on), ..Default::default() }))
        }
    }
}

/// Changes a group chat and tells how it went. The group is read again after
/// it, since a change of roles can change others with it.
pub fn change_group(conn: Connection, me: SteamId, active: ActiveGroups, group_id: GroupChatId, what: GroupChange, sink: Sink) {
    tokio::spawn(async move {
        let mine = matches!(what, GroupChange::Notify { .. } | GroupChange::MarkUnread(_) | GroupChange::AllowDirectMessages(_));
        let result = change(&conn, me, group_id, &what).await;
        if let Err(e) = &result {
            tracing::warn!("change of a group chat, {what:?}: {e}");
        }
        sink(Event::GroupChanged { group_id, change: what, result });
        if !mine {
            load_group_state(conn, me, group_id, active, sink);
        }
    });
}

/// The error of an upload for a picture that Steam refuses, by its result code.
fn refused(code: i64) -> &'static str {
    match code {
        8 => "Invalid image",
        15 => "Bad session",
        21 => "Not logged on",
        25 => "Image too large",
        37 => "A server error occurred",
        112 => "Limited users cannot upload images",
        _ => "Image failed to upload",
    }
}

/// The hash that Steam gives a picture it has taken.
fn picture_sha(answer: &serde_json::Value) -> Result<Vec<u8>, String> {
    let code = answer["success"].as_i64().unwrap_or(0);
    if code != 1 {
        return Err(refused(code).into());
    }
    let hex = answer["sha"].as_str().filter(|s| s.len() == 40 && s.is_ascii()).ok_or("Image failed to upload")?;
    (0..20).map(|i| u8::from_str_radix(&hex[2 * i..2 * i + 2], 16)).collect::<Result<_, _>>().map_err(|_| "Image failed to upload".into())
}

/// Gives a group chat a picture: it goes to the page where Steam's client
/// sends it, and its hash becomes that of the group.
pub async fn set_picture(conn: &Connection, web: &crate::market::Web, group_id: GroupChatId, picture: &crate::ChatPicture) -> Result<(), String> {
    use reqwest::multipart::{Form, Part};
    if picture.mime == "image/webp" {
        return Err("Choose a PNG, JPEG or GIF image.".into());
    }
    let origin = format!("https://{}", crate::chat_attachments::HOST);
    let part = Part::bytes(picture.bytes.to_vec()).file_name(picture.name.clone()).mime_str(picture.mime).map_err(|e| e.to_string())?;
    let answer = web
        .http
        .post(format!("{origin}/chat/avatarfileupload/"))
        .header("Origin", &origin)
        .header("Referer", format!("{origin}/chat/"))
        .multipart(Form::new().text("sessionid", web.session_id.clone()).part("avatar", part))
        .send()
        .await
        .map_err(|_| "Couldn't contact Steam Chat.")?;
    // A refusal has a body too, with the code of the reason.
    let sha = picture_sha(&answer.json().await.unwrap_or_default())?;
    let req = CChatRoomSetChatRoomGroupAvatarRequest { chat_group_id: Some(group_id), avatar_sha: Some(sha) };
    conn.call::<_, CChatRoomSetChatRoomGroupAvatarResponse>("ChatRoom.SetChatRoomGroupAvatar#1", &req).await.map(|_| ()).map_err(|e| match e {
        net::Error::EResult(15, _) => "You have to be an admin of the group to do this".into(),
        net::Error::EResult(8 | 10 | 32, _) => "A server error occurred".into(),
        _ => "Image failed to upload".into(),
    })
}

pub fn search_members(conn: Connection, group_id: GroupChatId, query: String, sink: Sink) {
    tokio::spawn(async move {
        let req = CChatRoomSearchMembersRequest {
            chat_group_id: Some(group_id),
            search_id: Some(1),
            search_text: Some(query),
            max_results: Some(50),
        };
        if let Ok(resp) = conn.call::<_, CChatRoomSearchMembersResponse>("ChatRoom.SearchMembers#1", &req).await {
            let mut results = Vec::new();
            for m in &resp.matching_members {
                if let Some(p) = &m.persona {
                    results.push(persona_from_proto(p));
                } else {
                    results.push(Persona { steam_id: account_to_steam_id(m.accountid() as u32), ..Default::default() });
                }
            }
            if !results.is_empty() {
                sink(Event::Personas(results.clone()));
            }
            sink(Event::GroupMemberSearch { group_id, results });
        }
    });
}

/// Handle incoming `ChatRoomClient.*` service notifications pushed by Steam CM.
pub fn handle_notification(conn: &Connection, me: SteamId, active: &ActiveGroups, name: &str, p: &net::Packet, sink: &Sink) -> net::Result<()> {
    if name.starts_with("ChatRoomClient.NotifyIncomingChatMessage") {
        let n: CChatRoomIncomingChatMessageNotification = p.body()?;
        let msg = message_from_notification(me, &n);
        let sender = msg.from;
        sink(Event::GroupMessage(msg));
        request_personas(conn, me, [sender]);
    } else if name.starts_with("ChatRoomClient.NotifyChatMessageModified") {
        let n: CChatRoomChatMessageModifiedNotification = p.body()?;
        let deleted: Vec<(u32, u32)> = n
            .messages
            .iter()
            .filter(|m| m.deleted())
            .map(|m| (m.server_timestamp(), m.ordinal()))
            .collect();
        if !deleted.is_empty() {
            sink(Event::GroupMessageDeleted {
                group_id: n.chat_group_id(),
                chat_id: n.chat_id(),
                messages: deleted,
            });
        }
    } else if name.starts_with("ChatRoomClient.NotifyMessageReaction") {
        let n: CChatRoomMessageReactionNotification = p.body()?;
        sink(Event::GroupMessageReaction {
            group_id: n.chat_group_id(),
            chat_id: n.chat_id(),
            timestamp: n.server_timestamp(),
            ordinal: n.ordinal(),
            reaction_type: n.reaction_type().into(),
            reaction: n.reaction().to_string(),
            reactor: n.reactor(),
            is_add: n.is_add(),
        });
    } else if name.starts_with("ChatRoomClient.NotifyAckChatMessageEcho") {
        let n: CChatRoomAckChatMessageNotification = p.body()?;
        sink(Event::GroupAck {
            group_id: n.chat_group_id(),
            chat_id: n.chat_id(),
            timestamp: n.timestamp(),
        });
    } else if name.starts_with("ChatRoomClient.NotifyMemberStateChange") {
        let n: CChatRoomMemberStateChangeNotification = p.body()?;
        if let Some(m) = &n.member {
            let member = member_from_proto(m);
            let id = member.steam_id;
            sink(Event::GroupMemberChanged {
                group_id: n.chat_group_id(),
                member,
                change: n.change().into(),
            });
            request_personas(conn, me, [id]);
        }
    } else if name.starts_with("ChatRoomClient.NotifyChatRoomHeaderStateChange") {
        let n: CChatRoomChatRoomHeaderStateNotification = p.body()?;
        if let Some(h) = &n.header_state {
            let mut g = ChatGroup { id: h.chat_group_id(), ..Default::default() };
            apply_header(&mut g, h);
            sink(Event::GroupHeaderUpdated(g));
        }
    } else if name.starts_with("ChatRoomClient.NotifyChatRoomGroupRoomsChange") {
        let n: CChatRoomChatRoomGroupRoomsChangeNotification = p.body()?;
        let mut g = ChatGroup::default();
        apply_rooms(&mut g, n.default_chat_id(), &n.chat_rooms);
        sink(Event::GroupRoomsChanged {
            group_id: n.chat_group_id(),
            default_chat_id: n.default_chat_id(),
            rooms: g.rooms,
        });
    } else if name.starts_with("ChatRoomClient.NotifyChatGroupUserStateChanged") {
        let n: ChatRoomClientNotifyChatGroupUserStateChangedNotification = p.body()?;
        let gid = n.chat_group_id();
        // EChatRoomMemberStateChange: 2 Parted, 3 Kicked, 10 Banned.
        let change = n.user_action() as i32;
        if matches!(change, 2 | 3 | 10) {
            remove_active(active, gid);
            sink(Event::ChatGroupRemoved { group_id: gid, change });
        } else if let Some(summary) = &n.group_summary {
            let g = group_from_summary(summary, n.user_chat_group_state.as_ref());
            let ids = g.top_members.clone();
            sink(Event::ChatGroupUpdated(g));
            request_personas(conn, me, ids);
            // Activate the newly joined group for live messages.
            load_my_groups(conn.clone(), me, active.clone(), sink.clone());
        } else {
            load_my_groups(conn.clone(), me, active.clone(), sink.clone());
        }
    } else if name.starts_with("ChatRoomClient.NotifyChatRoomDisconnect") {
        load_my_groups(conn.clone(), me, active.clone(), sink.clone());
    } else if name.starts_with("ChatRoomClient.NotifyMemberListViewUpdated") {
        let n: CChatRoomClientMemberListViewUpdatedNotification = p.body()?;
        let gid = n.chat_group_id();
        let mut personas = Vec::new();
        let mut members = Vec::new();
        for p in &n.subscribed_personas {
            personas.push(persona_from_proto(p));
        }
        for entry in &n.members {
            let acct = entry.accountid();
            if let Some(p) = &entry.persona {
                personas.push(persona_from_proto(p));
            }
            // In `MemberListViewEntry`, `rank` is the sorted list index (0..N), not EChatRoomGroupRank.
            members.push(ChatGroupMember {
                steam_id: account_to_steam_id(acct),
                account_id: acct,
                rank: 20,
                state: 2,
                time_kick_expire: 0,
                role_ids: Vec::new(),
            });
        }
        if !personas.is_empty() {
            sink(Event::Personas(personas));
        }
        if !members.is_empty() {
            let total = n.member_summary.as_ref().map(|sum| (sum.ingame() + sum.online() + sum.offline()).max(0) as u32);
            sink(Event::GroupMembersUpdated { group_id: gid, members, total, virtualized: true });
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn avatar_url_restricts_ugc_urls_to_trusted_steam_https_hosts() {
        let trusted = "https://steamusercontent-a.akamaihd.net/ugc/12345/abc/";
        assert_eq!(avatar_url(&[], trusted, 0).as_deref(), Some(trusted));
        // Arbitrary third-party URLs or HTTP URLs must be rejected and fall back.
        assert_eq!(avatar_url(&[], "https://tracker.evil.example/pixel.png", 0), None);
        assert_eq!(avatar_url(&[], "http://steamusercontent-a.akamaihd.net/ugc/1/", 0), None);
        assert_eq!(
            avatar_url(&[], "https://tracker.evil.example/pixel.png", 440),
            Some(model::art::header(440))
        );
    }

    const ME: SteamId = 76561197960265738;
    const OTHER: SteamId = 76561197960265748;

    struct Bench {
        conn: Connection,
        sent: tokio::sync::mpsc::UnboundedReceiver<Vec<u8>>,
        sink: Sink,
        events: tokio::sync::mpsc::UnboundedReceiver<Event>,
    }

    impl Bench {
        fn new() -> Self {
            let (conn, sent) = Connection::loopback();
            conn.set_session(1, 1);
            let (tx, events) = tokio::sync::mpsc::unbounded_channel();
            Self { conn, sent, sink: Arc::new(move |e| _ = tx.send(e)), events }
        }

        fn change(&self, what: GroupChange) {
            change_group(self.conn.clone(), ME, Default::default(), 7, what, self.sink.clone());
        }

        /// The next call: its name and what it says.
        async fn call(&mut self) -> (String, net::Packet) {
            let bytes = tokio::time::timeout(std::time::Duration::from_secs(5), self.sent.recv()).await.expect("no call").unwrap();
            let p = net::Packet::decode(&bytes).unwrap().unwrap();
            (p.header.target_job_name().trim_start_matches("ChatRoom.").trim_end_matches("#1").to_owned(), p)
        }

        fn answer(&self, p: net::Packet, code: i32, body: Vec<u8>) {
            let header = CMsgProtoBufHeader { jobid_target: p.header.jobid_source, eresult: Some(code), ..Default::default() };
            self.conn.receive(net::Packet { header, body, ..p });
        }

        async fn result(&mut self) -> (GroupChange, Result<(), String>) {
            loop {
                let e = tokio::time::timeout(std::time::Duration::from_secs(5), self.events.recv()).await.expect("no event").unwrap();
                if let Event::GroupChanged { group_id: 7, change, result } = e {
                    return (change, result);
                }
            }
        }
    }

    /// The group with a role that may change roles and one that may ban and has
    /// a right that nobody here knows, field 40.
    fn state(owner: u32, second_manager: bool) -> Vec<u8> {
        let member = |id: SteamId, role_ids: Vec<u64>| CChatRoomMember { accountid: Some(steam_id_to_account(id)), state: Some(2), role_ids, ..Default::default() };
        let role = |id, ordinal| CChatRole { role_id: Some(id), name: Some(id.to_string()), ordinal: Some(ordinal) };
        let header = CChatRoomGroupHeaderState { chat_group_id: Some(7), accountid_owner: Some(owner), default_role_id: Some(9), roles: vec![role(1, 0), role(2, 1), role(9, 2)], ..Default::default() };
        let members = vec![member(ME, vec![1, 9]), member(OTHER, if second_manager { vec![1, 9] } else { vec![2, 9] })];
        let state = CChatRoomGroupState { header_state: Some(header), members, ..Default::default() };
        let mut body = CChatRoomGetChatRoomGroupStateResponse { state: Some(state) }.encode_to_vec();
        let manager = CChatRoleActions { role_id: Some(1), can_change_group_roles: Some(true), ..Default::default() }.encode_to_vec();
        let mut other = CChatRoleActions { role_id: Some(2), can_ban: Some(true), can_view_history: Some(true), ..Default::default() }.encode_to_vec();
        other.extend(UNKNOWN);
        let raw = RawState { state: Some(RawGroup { header: Some(RawHeader { role_actions: vec![manager, other] }) }) };
        body.extend(raw.encode_to_vec());
        body
    }

    /// Field 40 with the value 1.
    const UNKNOWN: [u8; 3] = [0xc0, 0x02, 1];

    #[tokio::test]
    async fn one_right_changes_and_the_others_stay() {
        let mut b = Bench::new();
        let what = GroupChange::SetRight { role: 2, right: ChatRight::Kick, on: true };
        b.change(what.clone());
        let (method, p) = b.call().await;
        assert_eq!(method, "GetChatRoomGroupState", "the rights are read anew");
        b.answer(p, 1, state(0, false));
        let (method, p) = b.call().await;
        assert_eq!(method, "ReplaceRoleActions");
        let req: CChatRoomReplaceRoleActionsRequest = p.body().unwrap();
        assert_eq!((req.chat_group_id(), req.role_id()), (7, 2));
        assert_eq!(req.actions.unwrap(), CChatRoleActions { role_id: Some(2), can_ban: Some(true), can_view_history: Some(true), can_kick: Some(true), ..Default::default() });
        let raw = p.body::<RawReplace>().unwrap().actions.unwrap();
        assert!(raw.windows(3).any(|w| w == UNKNOWN), "a right that is not known goes back as it came: {raw:?}");
        b.answer(p, 1, Vec::new());
        assert_eq!(b.result().await, (what, Ok(())));

        // What is there already is taken away, too.
        let off = with_right(raw, ChatRight::Kick, false);
        let read = CChatRoleActions::decode(&off[..]).unwrap();
        assert_eq!((read.can_kick, read.can_ban), (Some(false), Some(true)));
        for right in [ChatRight::Channels, ChatRight::Kick, ChatRight::Ban, ChatRight::Invite, ChatRight::Details, ChatRight::Chat, ChatRight::EditRoles, ChatRight::AssignRoles, ChatRight::MentionAll, ChatRight::Broadcast] {
            let mut expected = ChatRoleActions::default();
            *expected.of(right) = true;
            assert_eq!(role_actions_from_proto(&CChatRoleActions::decode(&with_right(Vec::new(), right, true)[..]).unwrap()), expected);
        }
    }

    #[tokio::test]
    async fn two_changes_of_a_role_do_not_undo_each_other() {
        let mut b = Bench::new();
        b.change(GroupChange::SetRight { role: 2, right: ChatRight::Kick, on: true });
        b.change(GroupChange::SetRight { role: 2, right: ChatRight::Ban, on: false });
        let (_, p) = b.call().await;
        b.answer(p, 1, state(0, false));
        let (method, first) = b.call().await;
        assert_eq!(method, "ReplaceRoleActions", "the second one waits");
        assert!(b.sent.try_recv().is_err());
        b.answer(first, 1, Vec::new());
        let mut next = b.call().await;
        while next.0 != "GetChatRoomGroupState" {
            next = b.call().await;
        }
    }

    #[tokio::test]
    async fn the_last_one_who_can_change_the_roles_keeps_that() {
        for what in [GroupChange::SetRight { role: 1, right: ChatRight::EditRoles, on: false }, GroupChange::TakeRole { steam_id: ME, role: 1 }, GroupChange::DeleteRole { role: 1 }] {
            let mut b = Bench::new();
            b.change(what.clone());
            let (_, p) = b.call().await;
            b.answer(p, 1, state(0, false));
            assert_eq!(b.result().await, (what.clone(), Err(LAST_MANAGER.to_owned())));
            // The owner can change them whatever the roles say.
            b.change(what.clone());
            let mut next = b.call().await;
            while next.0 != "GetChatRoomGroupState" {
                next = b.call().await;
            }
            b.answer(next.1, 1, state(30, false));
            let (method, p) = b.call().await;
            assert!(["ReplaceRoleActions", "DeleteRoleFromUser", "DeleteRole"].contains(&&method[..]), "{what:?}: {method}");
            b.answer(p, 1, Vec::new());
            assert_eq!(b.result().await, (what, Ok(())));
        }
        let mut b = Bench::new();
        b.change(GroupChange::TakeRole { steam_id: ME, role: 1 });
        let (_, p) = b.call().await;
        b.answer(p, 1, state(0, true));
        let (method, p) = b.call().await;
        let req: CChatRoomDeleteRoleFromUserRequest = p.body().unwrap();
        assert_eq!((&method[..], req.role_id(), req.steamid()), ("DeleteRoleFromUser", 1, ME), "another member is left who can");
        b.answer(p, 1, Vec::new());
        assert_eq!(b.result().await.1, Ok(()));
        // Nothing is written when the roles cannot be read.
        let mut b = Bench::new();
        b.change(GroupChange::DeleteRole { role: 2 });
        let (_, p) = b.call().await;
        b.answer(p, 15, Vec::new());
        assert!(b.result().await.1.is_err());
    }

    #[tokio::test]
    async fn every_change_has_its_call() {
        let mut b = Bench::new();
        macro_rules! check {
            ($what:expr, $method:literal, $req:ty, |$r:ident| $got:expr => $expected:expr) => {
                b.change($what);
                let (method, p) = b.call().await;
                let $r: $req = p.body().unwrap();
                assert_eq!((&method[..], $r.chat_group_id(), $got), ($method, 7, $expected));
                b.answer(p, 1, Vec::new());
                assert_eq!(b.result().await, ($what, Ok(())));
                if !matches!($what, GroupChange::Notify { .. } | GroupChange::MarkUnread(_) | GroupChange::AllowDirectMessages(_)) {
                    assert_eq!(b.call().await.0, "SetSessionActiveChatRoomGroups", "the group is read again");
                }
            };
        }
        check!(GroupChange::CreateRole { name: "Crew".into() }, "CreateRole", CChatRoomCreateRoleRequest, |r| r.name() => "Crew");
        check!(GroupChange::RenameRole { role: 2, name: "Crew".into() }, "RenameRole", CChatRoomRenameRoleRequest, |r| (r.role_id(), r.name()) => (2, "Crew"));
        check!(GroupChange::MoveRole { role: 2, ordinal: 0 }, "ReorderRole", CChatRoomReorderRoleRequest, |r| (r.role_id(), r.ordinal) => (2, Some(0)));
        check!(GroupChange::GiveRole { steam_id: OTHER, role: 2 }, "AddRoleToUser", CChatRoomAddRoleToUserRequest, |r| (r.role_id(), r.steamid()) => (2, OTHER));
        check!(GroupChange::MoveChannel { chat_id: 3, after: 4 }, "ReorderChatRoom", CChatRoomReorderChatRoomRequest, |r| (r.chat_id(), r.move_after_chat_id()) => (3, 4));
        check!(GroupChange::RevokeInvite { steam_id: OTHER }, "RevokeInviteToGroup", CChatRoomRevokeInviteRequest, |r| r.steamid() => OTHER);
        type Prefs = CChatRoomSetUserChatGroupPreferencesRequest;
        let of_group = |r: &Prefs| r.chat_group_preferences.as_ref().map(|p| (p.desktop_notification_level, p.unread_indicator_muted, p.direct_messages_allowed));
        let of_channels = |r: &Prefs| r.chat_room_preferences.iter().map(|p| (p.chat_id(), p.desktop_notification_level, p.unread_indicator_muted)).collect::<Vec<_>>();
        check!(GroupChange::Notify { chat_id: None, level: 2 }, "SetUserChatGroupPreferences", Prefs, |r| (of_group(&r), of_channels(&r)) => (Some((Some(2), None, None)), vec![]));
        check!(GroupChange::Notify { chat_id: None, level: 4 }, "SetUserChatGroupPreferences", Prefs, |r| of_group(&r) => Some((Some(4), Some(false), None)));
        check!(GroupChange::Notify { chat_id: Some(3), level: 0 }, "SetUserChatGroupPreferences", Prefs, |r| (of_group(&r), of_channels(&r)) => (None, vec![(3, Some(0), None)]));
        check!(GroupChange::MarkUnread(false), "SetUserChatGroupPreferences", Prefs, |r| of_group(&r) => Some((None, Some(true), None)));
        check!(GroupChange::AllowDirectMessages(true), "SetUserChatGroupPreferences", Prefs, |r| of_group(&r) => Some((None, None, Some(true))));
    }

    #[tokio::test]
    async fn a_kick_ends_later_than_now() {
        let mut b = Bench::new();
        kick_member(b.conn.clone(), 7, OTHER, 3600, b.sink.clone());
        let (_, p) = b.call().await;
        let ends = p.body::<CChatRoomKickUserRequest>().unwrap().expiration();
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i32;
        assert!((now + 3590..=now + 3600).contains(&ends), "{ends}");
    }

    #[tokio::test]
    async fn invited_people_are_listed() {
        let mut b = Bench::new();
        load_invited(b.conn.clone(), ME, 7, b.sink.clone());
        let (method, p) = b.call().await;
        assert_eq!(method, "GetInviteList");
        let invite = CChatRoomGroupInvite { accountid: Some(20), accountid_actor: Some(10), time_invited: Some(99) };
        b.answer(p, 1, CChatRoomGetInviteListResponse { invites: vec![invite] }.encode_to_vec());
        let Some(Event::GroupInvited { group_id: 7, result: Ok(list) }) = b.events.recv().await else { panic!("no list") };
        assert_eq!(list, [GroupInvited { steam_id: OTHER, actor: ME, time: 99 }]);
    }

    #[tokio::test]
    async fn a_new_link_comes_after_the_list_that_has_it() {
        let mut b = Bench::new();
        create_invite_link(b.conn.clone(), 7, Some(1), 3600, b.sink.clone());
        let (method, p) = b.call().await;
        assert_eq!((method.as_str(), p.body::<CChatRoomCreateInviteLinkRequest>().unwrap().seconds_valid()), ("CreateInviteLink", 3600));
        b.answer(p, 1, CChatRoomCreateInviteLinkResponse { invite_code: Some("New".into()), seconds_valid: Some(3600) }.encode_to_vec());
        let (method, p) = b.call().await;
        assert_eq!(method, "GetInviteLinksForGroup");
        b.answer(p, 1, CChatRoomGetInviteLinksForGroupResponse::default().encode_to_vec());
        assert!(matches!(b.events.recv().await, Some(Event::GroupInviteLinks { group_id: 7, result: Ok(_) })));
        assert!(matches!(b.events.recv().await, Some(Event::GroupLinkMade { group_id: 7, result: Ok(code) }) if code == "New"));

        for (code, why) in [(15, "You don't have the right to do that in this group chat."), (112, "Steam doesn't let limited accounts do that."), (2, "Steam reported a failure")] {
            create_invite_link(b.conn.clone(), 7, Some(1), 3600, b.sink.clone());
            let (_, p) = b.call().await;
            b.answer(p, code, vec![]);
            let Some(Event::GroupLinkMade { result: Err(told), .. }) = b.events.recv().await else { panic!("no answer to {code}") };
            assert_eq!(told, format!("Couldn't create invite link: {why}"));
        }
    }

    #[test]
    fn a_picture_is_known_by_its_hash() {
        let sha = "00ff".repeat(10);
        assert_eq!(picture_sha(&serde_json::json!({"success": 1, "sha": sha})).unwrap()[..4], [0, 255, 0, 255]);
        assert_eq!(picture_sha(&serde_json::json!({"success": 25})), Err("Image too large".into()));
        for answer in [serde_json::json!({"success": 1}), serde_json::json!({"success": 1, "sha": "zz".repeat(20)}), serde_json::Value::Null] {
            assert_eq!(picture_sha(&answer), Err("Image failed to upload".into()), "{answer}");
        }
    }

    #[test]
    fn the_level_of_a_channel_is_kept_when_only_the_rooms_come() {
        let user = CUserChatRoomState { chat_id: Some(1), desktop_notification_level: Some(2), ..Default::default() };
        let room = CChatRoomState { chat_id: Some(1), chat_name: Some("Home".into()), ..Default::default() };
        let mut g = ChatGroup { rooms: vec![channel_from_proto(&room, Some(&user))], ..Default::default() };
        apply_rooms(&mut g, 1, &[room]);
        assert_eq!(g.rooms[0].desktop_notification_level, 2);
    }
}
