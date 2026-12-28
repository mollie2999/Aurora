//! The friends of the demo account beyond the first six: enough for every group
//! of the list, with requests, a category, and what the card of a friend shows.
//! The names are invented.

use super::{BASE, ME};
use client::friends_add::Who;
use client::{Command, Event};
use model::{Alias, Comment, Comments, FoundUser, FriendCategory, FriendInvite, PeopleSearch, PageBadge, Persona, PersonaState, ProfileInfo, ProfilePage, ProfileWall, RecentGame, Relationship, SteamId};
use std::collections::BTreeMap;

const FIRST: SteamId = BASE + 120;

/// Who else is on the list, with their relation to the player.
pub fn others(now: u64) -> Vec<(Persona, Relationship)> {
    use PersonaState::*;
    use Relationship::{Friend, RequestInitiator, RequestRecipient};
    let list = [
        ("Orla", Online, Some(570), Some("Playing as Lina · 12 / 3 / 8"), Friend),
        ("Sable", Online, Some(730), Some("Competitive · Harbor [ 7 : 5 ]"), Friend),
        ("Tamsin", Away, Some(413150), Some("Riverland Farm · Spring 12"), Friend),
        ("Wren", Online, None, None, Friend),
        ("Ilya", Online, None, None, Friend),
        ("Kestrel", Away, None, None, Friend),
        ("Moss", Snooze, None, None, Friend),
        ("Adaeze", Offline, None, None, Friend),
        ("Corvin", Offline, None, None, Friend),
        ("Edda", Offline, None, None, Friend),
        ("Noor", Offline, None, None, Friend),
        ("Sunniva", Offline, None, None, Friend),
        ("Dorian", Online, None, None, RequestRecipient),
        ("Peregrine", Offline, None, None, RequestRecipient),
        ("Halcyon", Offline, None, None, RequestInitiator),
    ];
    let who = list.into_iter().enumerate().map(|(i, (name, state, game, rich, relation))| {
        let persona = Persona {
            steam_id: FIRST + i as u64,
            name: name.into(),
            state,
            game_app_id: game,
            rich_status: rich.map(String::from),
            last_logoff: Some(now - 5_400 * (i as u64 * i as u64)),
            nickname: (name == "Ilya").then(|| "Chess club".into()),
            ..Default::default()
        };
        (persona, relation)
    });
    who.collect()
}

pub fn categories() -> Event {
    Event::FriendCategories(vec![FriendCategory { id: 1, name: "Raid night".into(), members: vec![BASE + 100, BASE + 103, FIRST + 8] }])
}

/// The lists as they change while the demo runs.
pub struct People {
    friends: BTreeMap<SteamId, Relationship>,
    personas: BTreeMap<SteamId, Persona>,
    next_category: i32,
}

impl People {
    pub fn new(events: &[Event]) -> Self {
        let mut out = Self { friends: BTreeMap::new(), personas: BTreeMap::new(), next_category: 2 };
        for e in events {
            match e {
                Event::Friends(list) => out.friends.extend(list.iter().copied()),
                Event::Personas(list) => out.personas.extend(list.iter().map(|p| (p.steam_id, p.clone()))),
                _ => {}
            }
        }
        out
    }

    fn change(&mut self, id: SteamId, with: impl FnOnce(&mut Persona)) -> Event {
        let p = self.personas.entry(id).or_insert_with(|| Persona { steam_id: id, ..Default::default() });
        with(p);
        Event::Personas(vec![p.clone()])
    }

    pub fn is_away(&self, id: SteamId) -> bool {
        self.personas.get(&id).is_some_and(|p| matches!(p.state, PersonaState::Away | PersonaState::Snooze))
    }

    /// What Steam would say to a command about friends. Nothing for any other.
    pub fn answer(&mut self, cmd: &Command) -> Vec<Event> {
        let name = |id: &SteamId| self.personas.get(id).map(|p| p.name.clone()).unwrap_or_default();
        match cmd {
            Command::SetPersonaState(state) => vec![self.change(ME, |p| p.state = *state)],
            Command::SetNickname { steam_id, nickname } => vec![self.change(*steam_id, |p| p.nickname = nickname.clone())],
            Command::AddFriend { steam_id } => {
                let asked = self.friends.get(steam_id) == Some(&Relationship::RequestRecipient);
                self.friends.insert(*steam_id, if asked { Relationship::Friend } else { Relationship::RequestInitiator });
                vec![self.list()]
            }
            Command::RemoveFriend { steam_id } => {
                self.friends.remove(steam_id);
                vec![self.list()]
            }
            Command::BlockFriend { steam_id, block } => {
                self.friends.insert(*steam_id, if *block { Relationship::Blocked } else { Relationship::None });
                vec![self.list(), Event::Blocked { steam_id: *steam_id, result: Ok(*block) }]
            }
            Command::CreateFriendCategory { name, friends } => {
                self.next_category += 1;
                vec![Event::FriendCategoryChanged { id: self.next_category, name: Some(name.clone()), add: friends.clone(), remove: Vec::new() }]
            }
            Command::EditFriendCategory { id, name, add, remove } => {
                vec![Event::FriendCategoryChanged { id: *id, name: Some(name.clone()), add: add.clone(), remove: remove.clone() }]
            }
            Command::FindProfile { who } => {
                let id = match who {
                    Who::Player(id) | Who::Invite(id, _) => Some(*id),
                    Who::Named(name) => (name != "nobody").then_some(FIRST + 40),
                };
                let user = id.map(|id| FoundUser { steam_id: id, name: Some(name(&id)).filter(|n| !n.is_empty()).unwrap_or_else(|| "Isolde".into()), details: "Lisbon, Portugal".into(), ..Default::default() });
                vec![Event::ProfileFound { who: who.clone(), result: Ok(user) }]
            }
            Command::SearchPeople { text, page, .. } => {
                let person = |n: u64| FoundUser {
                    steam_id: FIRST + 200 + 20 * u64::from(*page) + n,
                    name: format!("{text} {}", ["the Bold", "of Ithaca", "Junior", "77", "again"][n as usize % 5]),
                    details: ["Lisbon, Portugal", "", "Oslo, Norway"][n as usize % 3].into(),
                    matched: if n % 4 == 1 { format!("Also known as: {text}ina") } else { String::new() },
                    ..Default::default()
                };
                let people = (0..if *page == 3 { 7 } else { 20 }).map(person).collect();
                vec![Event::PeopleFound { text: text.clone(), page: *page, result: Ok(PeopleSearch { text: text.clone(), page: *page, total: 47, people }) }]
            }
            Command::LoadFriendInvite { create } => {
                let link = format!("https://s.team/p/{}/demolink", client::friends_add::short_code(model::steam_id_to_account(ME)));
                vec![Event::FriendInvite(Ok(create.then_some(FriendInvite { link, expires: u64::MAX })))]
            }
            Command::RedeemFriendInvite { steam_id, .. } => {
                self.friends.insert(*steam_id, Relationship::Friend);
                vec![self.list(), Event::FriendInviteRedeemed { steam_id: *steam_id, result: Ok(()) }]
            }
            Command::DeleteFriendCategory { id } => vec![Event::FriendCategoryDeleted(*id)],
            Command::LoadAliases { steam_id } => {
                let list = [name(steam_id), format!("{} the Second", name(steam_id))].map(|name| Alias { name, changed: "12 Nov 2026".into() });
                vec![Event::Aliases { steam_id: *steam_id, result: Ok(list.into()) }]
            }
            // The first friend has a picture behind the card that moves, the second a still one, the others none.
            Command::LoadProfile { steam_id } if *steam_id != ME => {
                let witch = |file: &str| Some(model::art::community_item(&format!("items/1145350/{file}")));
                let (mini_background, mini_background_video) = match *steam_id - BASE {
                    100 => (witch("8ac14520901782a61c3d4b96a642039c4d665009.jpg"), witch("cd927395e99a6a6364ccb03515c72857d2ce1d38.mp4")),
                    101 => (Some(model::art::hero(620)), None),
                    _ => (None, None),
                };
                vec![Event::Profile(ProfileInfo { steam_id: *steam_id, mini_background, mini_background_video, ..Default::default() })]
            }
            Command::LoadProfilePage { steam_id, .. } if *steam_id != ME => {
                let level = 7 + (*steam_id % 60) as u32;
                let badge = PageBadge { name: "Pillar of Community".into(), detail: "500 XP".into(), icon: "https://community.akamai.steamstatic.com/public/images/badges/02_years/steamyears5_54.png".into(), ..Default::default() };
                let recent = vec![RecentGame { app_id: 620, name: "Portal 2".into(), details: vec!["61.4 h".into(), "26 Dec".into()], ..Default::default() }];
                // The first friend takes comments, the second only shows them, the third has none.
                let wall = match *steam_id - BASE {
                    100 => ProfileWall::Open,
                    101 => ProfileWall::ReadOnly,
                    102 => ProfileWall::Closed,
                    _ => ProfileWall::Unknown,
                };
                vec![Event::ProfilePage { steam_id: *steam_id, result: Ok(ProfilePage { level: Some(level), featured_badge: Some(badge), recent, wall, ..Default::default() }) }]
            }
            Command::LoadShowcases { steam_id, .. } if *steam_id != ME => vec![Event::Showcases { steam_id: *steam_id, result: Ok(Vec::new()) }],
            Command::LoadComments { steam_id, .. } if *steam_id != ME => {
                let items = if *steam_id == BASE + 102 { Vec::new() } else { vec![Comment { id: 1, author: BASE + 103, name: "Quartz".into(), avatar: Some(model::art::avatar(None)), time: 1_797_000_000, html: "Good game last night".into() }] };
                vec![Event::Comments { steam_id: *steam_id, result: Ok(Comments { total: items.len() as u32, items }) }]
            }
            // The first friend shows a wishlist. One of its games is in the library of the demo.
            Command::LoadUserWishlist { steam_id } => {
                let games: &[u32] = if *steam_id == BASE + 100 { &[1145350, 413150, 1868140, 367520] } else { &[] };
                vec![Event::UserWishlist { steam_id: *steam_id, result: Ok(games.iter().zip(1_790_000_000..).map(|(app, added)| (*app, added)).collect()) }]
            }
            _ => Vec::new(),
        }
    }

    fn list(&self) -> Event {
        Event::Friends(self.friends.iter().map(|(id, r)| (*id, *r)).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_demo_answers_requests_and_categories() {
        let mut people = People::new(&[Event::Friends(others(1_800_000_000).iter().map(|(p, r)| (p.steam_id, *r)).collect())]);
        let relation = |events: Vec<Event>, id: SteamId| match &events[0] {
            Event::Friends(list) => list.iter().find(|(who, _)| *who == id).map(|(_, r)| *r),
            other => panic!("{other:?}"),
        };
        let asks = FIRST + 12;
        assert_eq!(relation(people.answer(&Command::AddFriend { steam_id: asks }), asks), Some(Relationship::Friend));
        assert_eq!(relation(people.answer(&Command::RemoveFriend { steam_id: asks }), asks), None);
        assert_eq!(relation(people.answer(&Command::AddFriend { steam_id: asks }), asks), Some(Relationship::RequestInitiator));
        assert!(matches!(people.answer(&Command::DeleteFriendCategory { id: 1 })[..], [Event::FriendCategoryDeleted(1)]));
        assert!(people.answer(&Command::LoadRecentPlayers).is_empty());
    }
}
