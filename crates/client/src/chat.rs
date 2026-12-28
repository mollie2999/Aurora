//! Chats with friends, with the calls and messages that Steam's client uses:
//! what somebody wrote, reactions, and the emoticons, stickers and effects one
//! owns.

use crate::{ChatRecipient, Event, Sink};
use model::chat::{Emoticons, Owned};
use model::{ChatMessage, MessageReaction, SteamId, steam_id_to_account};
use net::Connection;
use proto::*;

/// Add a reaction to a message or take it back.
#[allow(clippy::too_many_arguments)]
pub fn update_reaction(conn: Connection, me: SteamId, friend: SteamId, timestamp: u32, ordinal: u32, reaction_type: i32, reaction: String, add: bool, sink: Sink) {
    tokio::spawn(async move {
        let req = CFriendMessagesUpdateMessageReactionRequest {
            steamid: Some(friend),
            server_timestamp: Some(timestamp),
            ordinal: Some(ordinal),
            reaction_type: Some(reaction_type),
            reaction: Some(reaction.clone()),
            is_add: Some(add),
        };
        match conn.call::<_, CFriendMessagesUpdateMessageReactionResponse>("FriendMessages.UpdateMessageReaction#1", &req).await {
            Ok(_) => sink(Event::MessageReaction { friend, timestamp, ordinal, reaction_type, reaction, reactor: me, is_add: add }),
            Err(e) => sink(Event::Error(format!("Couldn't update reaction: {e}"))),
        }
    });
}

/// Tells Steam's moderators of a message. `reason` is Steam's number for it.
#[allow(clippy::too_many_arguments)]
pub async fn report(conn: &Connection, me: SteamId, to: ChatRecipient, from: SteamId, (timestamp, ordinal): (u32, u32), reason: i32, text: String, language: String) -> net::Result<()> {
    match to {
        ChatRecipient::Friend(_) => {
            let req = friend_report(me, from, (timestamp, ordinal), reason, text, language);
            conn.call::<_, CFriendMessagesReportMessageResponse>("FriendMessages.ReportMessage#1", &req).await.map(|_| ())
        }
        ChatRecipient::Group { group_id, chat_id } => {
            let req = CChatRoomReportMessageRequest {
                chat_group_id: Some(group_id),
                chat_id: Some(chat_id),
                steamid_from: Some(from),
                timestamp: Some(timestamp),
                ordinal: Some(ordinal),
                report_reason: Some(reason),
                report_text: Some(text),
                language: Some(language),
                // A message whose author is known.
                subject_type: Some(5),
            };
            conn.call::<_, CChatRoomReportMessageResponse>("ChatRoom.ReportMessage#1", &req).await.map(|_| ())
        }
    }
}

fn friend_report(me: SteamId, from: SteamId, (timestamp, ordinal): (u32, u32), reason: i32, text: String, language: String) -> CFriendMessagesReportMessageRequest {
    CFriendMessagesReportMessageRequest {
        steamid_from: Some(from),
        steamid_to: Some(me),
        timestamp: Some(timestamp),
        ordinal: Some(ordinal),
        report_reason: Some(reason),
        report_text: Some(text),
        language: Some(language),
    }
}

pub fn reaction_from_notification(n: CFriendMessagesMessageReactionNotification) -> Event {
    Event::MessageReaction {
        friend: n.steamid_friend(),
        timestamp: n.server_timestamp(),
        ordinal: n.ordinal(),
        reaction_type: n.reaction_type().into(),
        reaction: n.reaction().to_string(),
        reactor: n.reactor(),
        is_add: n.is_add(),
    }
}

pub fn message_from_notification(me: SteamId, n: &CFriendMessagesIncomingMessageNotification) -> ChatMessage {
    let from = if n.local_echo() { me } else { n.steamid_friend() };
    // The markup keeps invites (game, lobby, group); the plain text loses them.
    let mut m = ChatMessage::new(n.steamid_friend(), from, n.message(), (n.rtime32_server_timestamp() as u64, n.ordinal()));
    if m.text.is_empty() && m.invite.is_none() && m.group_invite.is_none() && m.media.is_empty() {
        m.text = n.message_no_bbcode().to_string();
    }
    m
}

pub fn message_from_history(me: SteamId, friend: SteamId, m: &c_friend_messages_get_recent_messages_response::FriendMessage) -> ChatMessage {
    let from = me & 0xFFFF_FFFF_0000_0000 | m.accountid() as u64;
    let reactions = m
        .reactions
        .iter()
        .filter(|r| !r.reactors.is_empty())
        .map(|r| MessageReaction {
            reaction_type: r.reaction_type().into(),
            reaction: r.reaction().to_string(),
            count: r.reactors.len() as u32,
            reacted: r.reactors.contains(&steam_id_to_account(me)),
        })
        .collect();
    ChatMessage { reactions, ..ChatMessage::new(friend, from, m.message(), (m.timestamp() as u64, m.ordinal())) }
}

/// What Steam's list says. The flairs of groups are in it too, under names with
/// a "^": they are no emoticons for a chat.
pub fn emoticons(list: &CMsgClientEmoticonList) -> Emoticons {
    let owned = |name: &str, app_id, last_used: u32, received: u32| Owned { name: name.to_string(), app_id, last_used: last_used.into(), received: received.into() };
    Emoticons {
        emoticons: list.emoticons.iter().filter_map(|e| Some(owned(model::chat::emoticon_name(e.name())?, e.appid(), e.time_last_used(), e.time_received()))).collect(),
        stickers: list.stickers.iter().filter(|s| !s.name().is_empty()).map(|s| owned(s.name(), s.appid(), s.time_last_used(), s.time_received())).collect(),
        effects: list.effects.iter().filter(|e| !e.name().is_empty()).map(|e| owned(e.name(), e.appid(), 0, e.time_received())).collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ME: SteamId = 76561197960265728 + 5;
    const FRIEND: SteamId = 76561197960265728 + 9;

    #[test]
    fn the_list_of_emoticons_is_read() {
        use c_msg_client_emoticon_list::{Effect, Emoticon, Sticker};
        let emoticon = |name: &str, used| Emoticon { name: Some(name.into()), appid: Some(753), time_last_used: used, time_received: Some(7), ..Default::default() };
        let list = CMsgClientEmoticonList {
            emoticons: vec![emoticon(":steamhappy:", Some(40)), emoticon("^12^:flair:", None), emoticon(":steamsad:", None), emoticon(":../x:", None)],
            stickers: vec![Sticker { name: Some("Sticker_Hi".into()), time_last_used: Some(30), ..Default::default() }, Sticker::default()],
            effects: vec![Effect { name: Some("confetti".into()), infinite_use: Some(true), ..Default::default() }],
        };
        let e = emoticons(&list);
        let seen = |list: &[Owned]| list.iter().map(|e| (e.name.clone(), e.app_id, e.last_used, e.received)).collect::<Vec<_>>();
        assert_eq!(seen(&e.emoticons), [("steamhappy".into(), 753, 40, 7), ("steamsad".into(), 753, 0, 7)]);
        assert_eq!(seen(&e.stickers), [("Sticker_Hi".into(), 0, 30, 0)]);
        assert_eq!(seen(&e.effects), [("confetti".into(), 0, 0, 0)]);
    }

    #[test]
    fn a_report_says_who_wrote_to_whom() {
        let req = friend_report(ME, FRIEND, (77, 1), 16, "asks for my password".into(), "french".into());
        assert_eq!((req.steamid_from(), req.steamid_to(), req.timestamp(), req.ordinal(), req.report_reason, req.report_text(), req.language()), (FRIEND, ME, 77, 1, Some(16), "asks for my password", "french"));
    }

    #[test]
    fn a_notice_of_a_reaction_is_read() {
        let n = CFriendMessagesMessageReactionNotification {
            steamid_friend: Some(FRIEND),
            server_timestamp: Some(100),
            ordinal: Some(2),
            reactor: Some(ME),
            reaction_type: Some(2),
            reaction: Some("Sticker_Hi".into()),
            is_add: Some(true),
        };
        let Event::MessageReaction { friend, timestamp: 100, ordinal: 2, reaction_type: 2, reaction, reactor, is_add: true } = reaction_from_notification(n) else { panic!() };
        assert_eq!((friend, reactor, &reaction[..]), (FRIEND, ME, "Sticker_Hi"));
    }

    #[test]
    fn messages_keep_their_markup_and_reactions() {
        use c_friend_messages_get_recent_messages_response::{FriendMessage, friend_message::MessageReaction as Reaction};
        let reaction = |name: &str, kind, reactors: &[u32]| Reaction { reaction: Some(name.into()), reaction_type: Some(kind), reactors: reactors.to_vec() };
        let m = message_from_history(ME, FRIEND, &FriendMessage {
            accountid: Some(9),
            timestamp: Some(100),
            ordinal: Some(2),
            message: Some("[spoiler]hi[/spoiler] [emoticon]steamhappy[/emoticon]".into()),
            reactions: vec![reaction(":steamhappy:", 1, &[5, 9]), reaction("Sticker_Hi", 2, &[9]), reaction(":gone:", 1, &[])],
        });
        assert_eq!((m.from, m.time, m.ordinal, &m.text[..]), (FRIEND, 100, 2, "hi :steamhappy:"));
        assert_eq!(m.raw, "[spoiler]hi[/spoiler] [emoticon]steamhappy[/emoticon]");
        let seen: Vec<_> = m.reactions.iter().map(|r| (r.reaction_type, &r.reaction[..], r.count, r.reacted)).collect();
        assert_eq!(seen, [(1, ":steamhappy:", 2, true), (2, "Sticker_Hi", 1, false)]);

        let n = CFriendMessagesIncomingMessageNotification {
            steamid_friend: Some(FRIEND),
            message: Some(r#"[roomeffect type="snow"][/roomeffect]"#.into()),
            message_no_bbcode: Some("/roomeffect snow".into()),
            rtime32_server_timestamp: Some(100),
            ordinal: Some(3),
            local_echo: Some(true),
            ..Default::default()
        };
        let m = message_from_notification(ME, &n);
        assert_eq!((m.friend, m.from, m.time, m.ordinal, &m.text[..]), (FRIEND, ME, 100, 3, "/roomeffect snow"));
        assert_eq!(model::chat::rich(&m.raw), [model::chat::Part::Effect("snow".into())]);
        let m = message_from_notification(ME, &CFriendMessagesIncomingMessageNotification { local_echo: None, ..n });
        assert_eq!(m.from, FRIEND);
    }
}
