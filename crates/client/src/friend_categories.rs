//! Your categories of friends. Steam sends the list after the sign-in and what
//! other clients change in it later; what this client changes, it only confirms.

use crate::Event;
use model::{FriendCategory, SteamId};
use net::{Connection, emsg};
use proto::*;
use std::collections::BTreeMap;

const NOT_CREATED: &str = "The category could not be created.";
const NOT_CHANGED: &str = "The category could not be changed.";

/// What Steam's list means for the categories known so far.
pub(crate) fn received(list: CMsgClientFriendsGroupsList) -> Vec<Event> {
    let (removal, update) = (list.bremoval(), list.bincremental());
    let mut members: BTreeMap<i32, Vec<SteamId>> = BTreeMap::new();
    // A category can hold groups as well. They are no friends.
    for m in list.memberships.iter().filter(|m| !crate::community_actions::is_clan(m.ul_steam_id())) {
        members.entry(m.n_group_id()).or_default().push(m.ul_steam_id());
    }
    if removal {
        // With members it takes only those out of their categories.
        if list.memberships.is_empty() {
            return list.friend_groups.iter().map(|g| Event::FriendCategoryDeleted(g.n_group_id())).collect();
        }
        return members.into_iter().map(|(id, remove)| Event::FriendCategoryChanged { id, name: None, add: Vec::new(), remove }).collect();
    }
    let mut take = |id| members.remove(&id).unwrap_or_default();
    if !update {
        let all = list.friend_groups.iter().map(|g| FriendCategory { id: g.n_group_id(), name: g.str_group_name().into(), members: take(g.n_group_id()) });
        return vec![Event::FriendCategories(all.collect())];
    }
    let mut changes: Vec<Event> = Vec::new();
    for g in &list.friend_groups {
        changes.push(Event::FriendCategoryChanged { id: g.n_group_id(), name: Some(g.str_group_name().into()), add: take(g.n_group_id()), remove: Vec::new() });
    }
    changes.extend(members.into_iter().map(|(id, add)| Event::FriendCategoryChanged { id, name: None, add, remove: Vec::new() }));
    changes
}

pub(crate) async fn create(conn: &Connection, me: SteamId, name: String, friends: Vec<SteamId>) -> Event {
    let ask = CMsgClientCreateFriendsGroup { steamid: Some(me), groupname: Some(name.clone()), steamid_friends: friends.clone() };
    let answer = conn.request(emsg::AM_CLIENT_CREATE_FRIENDS_GROUP, &ask).await.and_then(|p| p.body::<CMsgClientCreateFriendsGroupResponse>());
    match answer {
        Ok(r) if r.eresult() == 1 => Event::FriendCategoryChanged { id: r.groupid(), name: Some(name), add: friends, remove: Vec::new() },
        other => failed(NOT_CREATED, other.map(|r| r.eresult())),
    }
}

pub(crate) async fn edit(conn: &Connection, id: i32, name: String, add: Vec<SteamId>, remove: Vec<SteamId>) -> Event {
    let ask = CMsgClientManageFriendsGroup { groupid: Some(id), groupname: Some(name.clone()), steamid_friends_added: add.clone(), steamid_friends_removed: remove.clone() };
    let answer = conn.request(emsg::AM_CLIENT_MANAGE_FRIENDS_GROUP, &ask).await.and_then(|p| p.body::<CMsgClientManageFriendsGroupResponse>());
    match answer {
        Ok(r) if r.eresult() == 1 => Event::FriendCategoryChanged { id, name: Some(name), add, remove },
        other => failed(NOT_CHANGED, other.map(|r| r.eresult())),
    }
}

pub(crate) async fn delete(conn: &Connection, me: SteamId, id: i32) -> Event {
    let ask = CMsgClientDeleteFriendsGroup { steamid: Some(me), groupid: Some(id) };
    let answer = conn.request(emsg::AM_CLIENT_DELETE_FRIENDS_GROUP, &ask).await.and_then(|p| p.body::<CMsgClientDeleteFriendsGroupResponse>());
    match answer {
        Ok(r) if r.eresult() == 1 => Event::FriendCategoryDeleted(id),
        other => failed(NOT_CHANGED, other.map(|r| r.eresult())),
    }
}

fn failed(text: &str, why: Result<u32, net::Error>) -> Event {
    tracing::warn!("friend categories: {why:?}");
    Event::StoreError(text.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use proto::c_msg_client_friends_groups_list::{FriendGroup, FriendGroupsMembership};

    fn list(removal: bool, update: bool, groups: &[(i32, &str)], members: &[(i32, SteamId)]) -> Vec<String> {
        let wire = CMsgClientFriendsGroupsList {
            bremoval: Some(removal),
            bincremental: Some(update),
            friend_groups: groups.iter().map(|(id, name)| FriendGroup { n_group_id: Some(*id), str_group_name: Some((*name).into()) }).collect(),
            memberships: members.iter().map(|(id, friend)| FriendGroupsMembership { ul_steam_id: Some(*friend), n_group_id: Some(*id) }).collect(),
        };
        received(CMsgClientFriendsGroupsList::decode(&wire.encode_to_vec()[..]).unwrap()).iter().map(|e| format!("{e:?}")).collect()
    }

    #[test]
    fn a_full_list_replaces_and_an_update_adds() {
        assert_eq!(
            list(false, false, &[(1, "Raid"), (2, "Chess")], &[(1, 70), (1, 71)]),
            ["FriendCategories([FriendCategory { id: 1, name: \"Raid\", members: [70, 71] }, FriendCategory { id: 2, name: \"Chess\", members: [] }])"]
        );
        // No category left: the empty list counts too.
        assert_eq!(list(false, false, &[], &[]), ["FriendCategories([])"]);
        assert_eq!(
            list(false, true, &[(3, "New")], &[(3, 72), (1, 73)]),
            [
                "FriendCategoryChanged { id: 3, name: Some(\"New\"), add: [72], remove: [] }",
                "FriendCategoryChanged { id: 1, name: None, add: [73], remove: [] }",
            ]
        );
    }

    #[test]
    fn a_removal_takes_the_friends_it_names_or_the_category() {
        assert_eq!(list(true, true, &[(1, "Raid")], &[(1, 70)]), ["FriendCategoryChanged { id: 1, name: None, add: [], remove: [70] }"]);
        assert_eq!(list(true, true, &[(1, "Raid")], &[]), ["FriendCategoryDeleted(1)"]);
    }

    #[test]
    fn groups_are_no_members_of_a_category() {
        let clan = 103582791429521412;
        assert_eq!(list(false, false, &[(1, "Raid")], &[(1, 70), (1, clan)]), ["FriendCategories([FriendCategory { id: 1, name: \"Raid\", members: [70] }])"]);
        // Taking a group out of a category leaves the category.
        assert_eq!(list(true, true, &[(1, "Raid")], &[(1, clan)]), [""; 0]);
    }
}
