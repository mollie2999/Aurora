//! Native notifications are independent of Aurora's in-window toasts.

use crate::app::Prefs;
use client::{Event, State};
use model::{AppId, ChatMessage, Persona, PersonaState, Relationship, SteamId};
use std::collections::HashMap;
use tokio::runtime::Runtime;

type Presence = (PersonaState, Option<AppId>);

#[derive(Default)]
pub struct Notifications {
    // The UI's persona cache can include offline snapshots from an earlier login.
    seen: HashMap<SteamId, Presence>,
}

enum Update<'a> {
    Presence(&'a Persona, Option<Presence>),
    Message(&'a ChatMessage),
}

fn notification(state: &State, prefs: &Prefs, update: Update<'_>) -> Option<(String, String)> {
    let id = match update {
        Update::Presence(p, _) => p.steam_id,
        Update::Message(m) => m.from,
    };
    if id == state.steam_id || prefs.muted_friend_notifications.contains(&id) {
        return None;
    }
    match update {
        Update::Message(m) if prefs.desktop_friend_message && m.from == m.friend && state.friends.get(&id) == Some(&Relationship::Friend) => {
            let body = crate::builtin::chat_render::toast_preview(&m.text, &m.media);
            Some((state.persona(id).display_name(), body))
        }
        Update::Presence(p, Some((old_state, old_game))) => {
            // If both transitions arrive together, show just the more specific one.
            if let (true, None, Some(game)) = (prefs.desktop_friend_game, old_game, p.game_app_id) {
                let game = state.app_name(game).or(p.game_name.as_deref()).unwrap_or(i18n::t!("a game"));
                return Some((p.display_name(), i18n::t!("Playing {game}", game = game)));
            }
            let online = !matches!(p.state, PersonaState::Offline | PersonaState::Invisible);
            (prefs.desktop_friend_online && old_state == PersonaState::Offline && online)
                .then(|| (p.display_name(), i18n::t!("Came online").into()))
        }
        _ => None,
    }
}

impl Notifications {
    pub fn on_event(&mut self, event: &Event, state: &State, prefs: &Prefs, rt: &Runtime) {
        for (title, body) in self.collect(event, state, prefs) {
            send(rt, title, body);
        }
    }

    fn collect(&mut self, event: &Event, state: &State, prefs: &Prefs) -> Vec<(String, String)> {
        let mut out = Vec::new();
        match event {
            Event::LoggedIn { .. } => self.seen.clear(),
            Event::Personas(list) if state.online() => {
                for p in list {
                    if state.friends.get(&p.steam_id) != Some(&Relationship::Friend) {
                        continue;
                    }
                    // Nicknames can arrive before the first presence packet.
                    if p.name.is_empty() && p.state == PersonaState::Offline && !p.in_game() {
                        continue;
                    }
                    // Establish a baseline per friend, even when notifications are muted.
                    let old = self.seen.insert(p.steam_id, (p.state, p.game_app_id));
                    out.extend(notification(state, prefs, Update::Presence(p, old)));
                }
            }
            Event::Message(m) => out.extend(notification(state, prefs, Update::Message(m))),
            _ => {}
        }
        out
    }
}

fn send(rt: &Runtime, title: String, body: String) {
    rt.spawn(async move {
        if let Err(error) = notify(&title, &body).await {
            tracing::debug!(%error, "Desktop notification failed");
        }
    });
}

async fn notify(title: &str, body: &str) -> zbus::Result<()> {
    #[derive(Default)]
    struct Session {
        generation: u64,
        conn: Option<zbus::Connection>,
    }

    static SESSION: std::sync::LazyLock<tokio::sync::Mutex<Session>> =
        std::sync::LazyLock::new(|| tokio::sync::Mutex::new(Session::default()));

    let actions: &[&str] = &[];
    // Notification servers may interpret the body as markup.
    let body = body.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");

    for attempt in 0..2 {
        let (generation, conn) = {
            let mut guard = SESSION.lock().await;
            if let Some(conn) = guard.conn.clone() {
                (guard.generation, conn)
            } else {
                let conn = zbus::Connection::session().await?;
                guard.generation = guard.generation.wrapping_add(1);
                guard.conn = Some(conn.clone());
                (guard.generation, conn)
            }
        };
        let hints = HashMap::<&str, zbus::zvariant::Value>::new();
        match conn
            .call_method(
                Some("org.freedesktop.Notifications"),
                "/org/freedesktop/Notifications",
                Some("org.freedesktop.Notifications"),
                "Notify",
                &("Aurora", 0u32, "", title, body.as_str(), actions, hints, -1i32),
            )
            .await
        {
            Ok(_) => return Ok(()),
            Err(err) if is_connection_error(&err) => {
                // Only invalidate if another task has not already replaced this connection.
                let mut guard = SESSION.lock().await;
                if guard.generation == generation {
                    guard.conn = None;
                }
                if attempt == 1 {
                    return Err(err);
                }
            }
            Err(err) => return Err(err),
        }
    }
    Ok(())
}

fn is_connection_error(err: &zbus::Error) -> bool {
    match err {
        zbus::Error::InputOutput(_) | zbus::Error::InvalidReply | zbus::Error::Failure(_) => true,
        zbus::Error::MethodError(name, _, _) => name.as_str() == "org.freedesktop.DBus.Error.Disconnected",
        zbus::Error::FDO(err) => matches!(err.as_ref(), zbus::fdo::Error::Disconnected(_) | zbus::fdo::Error::IOError(_)),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use PersonaState::{Away, Offline, Online};

    fn setup() -> (State, Prefs, Notifications) {
        let mut state = State::default();
        state.apply(&Event::LoggedIn { steam_id: 1, account: "me".into() });
        state.friends.insert(2, Relationship::Friend);
        state.friends.insert(3, Relationship::Friend);
        let prefs = Prefs {
            desktop_friend_online: true,
            desktop_friend_game: true,
            desktop_friend_message: true,
            ..Prefs::default()
        };
        (state, prefs, Notifications::default())
    }

    fn persona(steam_id: SteamId, state: PersonaState, game_app_id: Option<AppId>) -> Persona {
        Persona { steam_id, state, game_app_id, name: format!("Friend {steam_id}"), ..Default::default() }
    }

    #[test]
    fn first_presence_is_silent_per_friend_and_login() {
        let (state, prefs, mut n) = setup();
        let nickname = Persona { steam_id: 2, nickname: Some("Alex".into()), ..Default::default() };
        let playing = Event::Personas(vec![persona(2, Online, Some(10))]);
        for event in [
            Event::Personas(vec![nickname]),
            playing.clone(),
            Event::Personas(vec![persona(3, Online, None)]),
            Event::Personas(vec![persona(2, Offline, None)]),
            Event::LoggedIn { steam_id: 1, account: "me".into() },
            playing,
        ] {
            assert!(n.collect(&event, &state, &prefs).is_empty());
        }
    }

    #[test]
    fn partial_group_persona_preserves_friend_presence() {
        for game in [None, Some(10)] {
            let (mut state, prefs, mut n) = setup();
            let online = Event::Personas(vec![persona(2, Online, game)]);
            let partial = Event::GroupPersonas(vec![Persona { steam_id: 2, name: "Alex".into(), ..Default::default() }]);
            for event in [&online, &partial, &online] {
                assert!(n.collect(event, &state, &prefs).is_empty());
                state.apply(event);
                assert_eq!(n.seen.get(&2), Some(&(Online, game)));
                let friend = state.persona(2);
                assert_eq!((friend.state, friend.game_app_id), (Online, game));
            }
        }
    }

    #[test]
    fn only_online_and_game_start_edges_notify() {
        let (state, prefs, mut n) = setup();
        let mut count = |s, game| n.collect(&Event::Personas(vec![persona(2, s, game)]), &state, &prefs).len();
        assert_eq!(count(Offline, None), 0);
        assert_eq!(count(Online, None), 1);
        assert_eq!(count(Away, None), 0);
        assert_eq!(count(Online, Some(10)), 1);
        assert_eq!(count(Online, Some(10)), 0);
        assert_eq!(count(Online, Some(20)), 0);
        assert_eq!(count(Offline, None), 0);
        assert_eq!(count(Online, Some(20)), 1);
    }

    #[test]
    fn switches_and_mute_filter_activity_without_replaying_it() {
        let (state, mut prefs, mut n) = setup();
        let offline = Event::Personas(vec![persona(2, Offline, None)]);
        let playing = Event::Personas(vec![persona(2, Online, Some(10))]);
        let legacy: Prefs = serde_json::from_str("{}").unwrap();
        assert!(n.collect(&offline, &state, &prefs).is_empty());
        assert!(n.collect(&playing, &state, &legacy).is_empty());
        prefs.muted_friend_notifications.insert(2);
        let mut prefs: Prefs = serde_json::from_str(&serde_json::to_string(&prefs).unwrap()).unwrap();
        assert!(n.collect(&offline, &state, &prefs).is_empty());
        assert!(n.collect(&playing, &state, &prefs).is_empty());
        prefs.muted_friend_notifications.clear();
        assert!(n.collect(&playing, &state, &prefs).is_empty());
        prefs.desktop_friend_online = false;
        n.collect(&offline, &state, &prefs);
        assert!(n.collect(&Event::Personas(vec![persona(2, Online, None)]), &state, &prefs).is_empty());
        assert_eq!(n.collect(&playing, &state, &prefs).len(), 1);
    }

    #[test]
    fn only_enabled_incoming_friend_messages_notify() {
        let (state, mut prefs, mut n) = setup();
        let message = |from, friend| Event::Message(ChatMessage {
            from, friend, text: "hello".into(), time: 0, invite: None, group_invite: None, media: vec![],
        });
        assert!(n.collect(&message(1, 2), &state, &prefs).is_empty());
        assert!(n.collect(&message(4, 4), &state, &prefs).is_empty());
        prefs.muted_friend_notifications.insert(2);
        assert!(n.collect(&message(2, 2), &state, &prefs).is_empty());
        assert_eq!(n.collect(&message(3, 3), &state, &prefs)[0].1, "hello");
        prefs.desktop_friend_message = false;
        assert!(n.collect(&message(3, 3), &state, &prefs).is_empty());
    }
}
