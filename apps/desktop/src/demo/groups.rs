//! Steam groups and discussions of the demo. Joining, answering an invitation
//! and writing change what the demo shows, and nothing leaves this computer.

use super::{BASE, ME};
use client::Event;
use client::community_actions::{ClanRelationship as Clan, NewTopicForm, ReplyTarget, Subforum};
use client::hub::{self, Announced, Cache, EventLine, Forum, Group, GroupPost, Join, Member, Members, Post, Presence, Rank, Request, Response, Thread, Topic, TopicPage};
use model::{Comment, Comments, Persona, SteamId, art};
use std::collections::BTreeMap;
use store::events::EventKind;

const CLAN: u64 = 103582791429521408;
const OWLS: u64 = CLAN + 90_001;
const RUNNERS: u64 = CLAN + 90_002;
const POTTERS: u64 = CLAN + 90_003;
/// The addresses of these groups, which the profile of the demo leads to.
pub const NIGHT_OWLS: &str = "https://steamcommunity.com/groups/demo-night-owls";
const WHERE: [(u64, &str); 3] = [(OWLS, "demo-night-owls"), (RUNNERS, "demo-runners"), (POTTERS, "demo-potters")];
const TALK: &str = "https://steamcommunity.com/groups/demo-night-owls/discussions/0/4101/";
const NEWS_TALK: &str = "https://steamcommunity.com/groups/demo-night-owls/eventcomments/4201/";

/// The hub pages of the demo as they are now, and the account's place in groups.
pub struct Community {
    clans: BTreeMap<SteamId, Clan>,
    pages: Cache,
    next: u64,
}

impl Community {
    pub fn new(initial: &[Event]) -> Self {
        let mut own = Self { clans: BTreeMap::new(), pages: Cache::default(), next: 5000 };
        for e in initial {
            match e {
                Event::Clans(list) => own.clans = list.iter().copied().collect(),
                Event::Hub(r) => own.pages.apply(r),
                _ => {}
            }
        }
        own
    }

    fn place(&mut self, group: SteamId, place: Clan) -> Vec<Event> {
        if place == Clan::None { self.clans.remove(&group) } else { self.clans.insert(group, place) };
        vec![Event::Hub(Response::GroupChanged { group, result: Ok(()) }), Event::Clans(self.clans.iter().map(|(id, c)| (*id, *c)).collect())]
    }

    /// What the demo answers by itself. Nothing: it is a public page.
    pub fn answer(&mut self, request: &Request, now: u64) -> Vec<Event> {
        let posted = |to: &str, result: Result<String, String>| vec![Event::Hub(Response::Posted { to: to.to_owned(), result })];
        let me = |text: &str, id: u64| Post { id, author: ME, name: "You".into(), time: now, html: text.replace('\n', "<br>"), raw: text.to_owned(), ..Default::default() };
        let of = |key: &str| WHERE.iter().find(|(id, name)| key == *name || key == id.to_string()).map(|(id, _)| *id);
        self.next += 1;
        let answer = match request {
            Request::AnswerGroupInvite { group, accept } => return self.place(*group, if *accept { Clan::Member } else { Clan::None }),
            Request::JoinGroup { group, .. } => {
                let asks = matches!(self.pages.groups.get(&group.to_string()), Some(Ok(g)) if matches!(&g.join, Join::Button(words) if words.contains("Request")));
                return self.place(*group, if asks { Clan::PendingApproval } else { Clan::Member });
            }
            Request::LeaveGroup { group } => return self.place(*group, Clan::None),
            Request::Reply { thread_url, text, .. } => {
                let Some(Ok(thread)) = self.pages.threads.get_mut(&hub::thread_key(thread_url, 1)) else { return posted(thread_url, Err("The demo posts nothing.".into())) };
                thread.posts.push(me(text, self.next));
                thread.total += 1;
                return posted(thread_url, Ok(String::new()));
            }
            Request::NewTopic { key, form, subject, text, .. } => {
                let Some(Ok(page)) = self.pages.topics.get_mut(&format!("{key}#1")) else { return posted(key, Err("The demo posts nothing.".into())) };
                let url = format!("{}{}/", form.forum_url, self.next);
                page.topics.insert(0, Topic { id: self.next, title: subject.clone(), author: "You".into(), last_post: now, preview: text.clone(), url: url.clone(), ..Default::default() });
                page.total += 1;
                let thread = Thread { game: page.game.clone(), title: subject.clone(), forum: page.forum.clone(), forum_url: form.forum_url.clone(), op: me(text, self.next), page_size: 15, reply: Some(target(self.next)), ..Default::default() };
                self.pages.threads.insert(hub::thread_key(&url, 1), Ok(thread));
                return posted(key, Ok(url));
            }
            Request::GroupComment { group, text } => {
                for count in [model::COMMENTS_PER_PAGE, 50] {
                    if let Some(Ok(list)) = self.pages.group_comments.get_mut(&(*group, 0, count)) {
                        list.items.insert(0, Comment { id: self.next, author: ME, name: "You".into(), avatar: None, time: now, html: text.clone() });
                        list.total += 1;
                    }
                }
                return posted(&hub::comments_key(*group), Ok(String::new()));
            }
            Request::Thread { url, page, .. } => {
                let key = hub::thread_key(url, *page);
                self.pages.threads.get(&key).cloned().map(|result| Response::Thread { key, result })
            }
            Request::Topics { app_id, forum, page, .. } => {
                let key = hub::topics_key(*app_id, forum, *page);
                self.pages.topics.get(&key).cloned().map(|result| Response::Topics { key, result })
            }
            Request::Group { key, .. } => of(key).and_then(|id| self.pages.groups.get(&id.to_string()).cloned()).map(|result| Response::Group { key: key.clone(), result }),
            Request::GroupEvents { key, year, month, .. } => of(key).map(|id| {
                let planned = |id: u64, title: &str, time: u64| EventLine { id, title: title.into(), url: format!("{NIGHT_OWLS}/events/{id}"), time, about: "0 comments...".into() };
                let all = if id == OWLS { vec![planned(4402, "Friday session: two teams", now - now % 86_400 - 4 * 86_400 + 72_000), planned(4401, "Chess evening", now - now % 86_400 + 2 * 86_400 + 68_400)] } else { Vec::new() };
                let here = all.into_iter().filter(|e| ui::calendar_date(e.time).0 == *year && ui::calendar_date(e.time).1 == *month);
                let (coming, past) = here.partition(|e| e.time > now);
                Response::GroupEvents { key: hub::events_key(key, *year, *month), result: Ok(hub::Events { month: crate::steam::chat::month_name(*month).into(), coming, past }) }
            }),
            Request::GroupPosts { group, offset, .. } => of(&group.to_string()).map(|_| Response::GroupPosts { group: *group, offset: *offset, result: Ok(Vec::new()) }),
            Request::GroupComments { group, start, count } => of(&group.to_string()).map(|_| Response::GroupComments {
                group: *group,
                start: *start,
                count: *count,
                result: self.pages.group_comments.get(&(*group, *start, *count)).cloned().unwrap_or_else(|| Ok(Comments::default())),
            }),
            Request::GroupMembers { key, page, search, .. } => of(key).map(|_| {
                let words = search.to_lowercase();
                let list: Vec<Member> = members().into_iter().filter(|m| m.name.to_lowercase().contains(&words)).collect();
                let shown = format!("{} - {} of {} Members", list.len().min(1), list.len(), list.len());
                Response::GroupMembers { key: hub::members_key(key, *page, search), result: Ok(Members { list, shown, pages: 1 }) }
            }),
            _ => None,
        };
        answer.map(Event::Hub).into_iter().collect()
    }
}

fn target(topic: u64) -> ReplyTarget {
    ReplyTarget { owner: OWLS.to_string(), feature: "1".into(), topic: topic.to_string(), page_size: 15, ..Default::default() }
}

/// The form for a new discussion in a forum of the demo.
pub fn form(app_id: Option<u32>, forum_url: &str) -> NewTopicForm {
    let forum = |value: &str, name: &str, selected| Subforum { value: value.into(), name: name.into(), selected };
    NewTopicForm {
        owner: "1".into(),
        forum_type: "General".into(),
        feature: "0".into(),
        app_id,
        forum_url: forum_url.into(),
        can_post: true,
        has_form: true,
        subforums: vec![forum("General_0", "General Discussions", true), forum("General_1", "Events and ideas", false)],
        ..Default::default()
    }
}

/// Where an answer to a discussion of the demo goes.
pub fn reply(topic: u64) -> Option<ReplyTarget> {
    Some(target(topic))
}

fn members() -> Vec<Member> {
    let list = [
        ("Ferris", 100, Presence::InGame, "Portal 2", Some((Rank::Officer, "Group Owner"))),
        ("Nova", 101, Presence::InGame, "Dota 2", Some((Rank::Officer, "Group Officer"))),
        ("Quartz", 103, Presence::Online, "", Some((Rank::Moderator, "Group Moderator"))),
        ("You", 1, Presence::Online, "", None),
        ("Pixel", 102, Presence::Online, "", None),
        ("Juniper", 104, Presence::Offline, "", None),
        ("Marlow", 105, Presence::Offline, "", None),
    ];
    let member = |(name, id, presence, game, rank): (&str, u64, Presence, &str, Option<(Rank, &str)>)| {
        let word = match presence {
            Presence::InGame => "In-Game",
            Presence::Online => "Online",
            Presence::Offline => "Offline",
        };
        let lines = [word, game].into_iter().filter(|l| !l.is_empty()).map(String::from).collect();
        Member { id: BASE + id, name: name.into(), avatar: art::avatar(None), presence, rank: rank.map(|(r, w)| (r, w.into())), lines }
    };
    list.into_iter().map(member).collect()
}

pub fn events(now: u64) -> Vec<Event> {
    let day = 86_400;
    let mut out = vec![Event::Clans(vec![(OWLS, Clan::Member), (RUNNERS, Clan::Invited), (POTTERS, Clan::Invited)])];
    let named = |id, name: &str| Persona { steam_id: id, name: name.into(), ..Default::default() };
    out.push(Event::Personas(vec![named(OWLS, "Night Owls"), named(RUNNERS, "Any Percent Runners"), named(POTTERS, "Cozy Potters")]));
    out.push(Event::ClanCounts { clan: RUNNERS, members: 1204, online: 88, in_game: 31 });
    out.push(Event::ClanCounts { clan: POTTERS, members: 52, online: 0, in_game: 0 });

    let people = members();
    let part = |title: &str, rank: Option<Rank>| (title.to_owned(), people.iter().filter(|m| m.rank.as_ref().map(|r| r.0) == rank).cloned().collect::<Vec<_>>());
    let pictures = [1145360, 413150, 620, 570, 730, 292030, 440, 1203220];
    let topic = |id: u64, title: &str, author: &str, ago: u64, replies: u32, pinned| Topic {
        id,
        title: title.into(),
        author: author.into(),
        replies,
        last_post: now - ago,
        pinned,
        url: format!("{NIGHT_OWLS}/discussions/0/{id}/"),
        ..Default::default()
    };
    let topics = vec![
        topic(4100, "Who we are and how we play", "Ferris", 40 * day, 0, true),
        topic(4101, "Which co-op game on Friday?", "Nova", 5_400, 3, false),
        topic(4102, "Lost my mug during the last session", "Quartz", 3 * day, 0, false),
    ];
    let html = "<p class=\"bb_paragraph\">Friday at nine we start with two teams.</p><p class=\"bb_paragraph\"><b>What to bring</b></p><ul class=\"bb_ul\"><li>A headset</li><li>Something warm to drink</li></ul>";
    let owls = Group {
        id: OWLS,
        name: "Night Owls".into(),
        abbreviation: "OWLS".into(),
        url: "demo-night-owls".into(),
        headline: "Late games only".into(),
        summary: "We play <b>after ten in the evening</b> and stop when the birds start.<br><br>New here? Say hello in the discussions, then join the next session.<br><a class=\"bb_link\" href=\"https://steamcommunity.com/groups/demo-night-owls/discussions\">Our discussions</a>".into(),
        avatar: art::capsule(1145360),
        members: 1204,
        in_game: 31,
        online: 96,
        in_chat: 12,
        member_ids: people.iter().map(|m| m.id).collect(),
        join: Join::Unknown,
        facts: vec![("Founded".into(), "9 August, 2007".into()), ("Language".into(), "English".into())],
        games: vec![(620, "Portal 2".into(), art::header(620)), (1145360, "Hades".into(), art::header(1145360))],
        faces: (0..33).map(|i| art::capsule(pictures[i % pictures.len()])).collect(),
        people: vec![part("Administrators", Some(Rank::Officer)), part("Moderators", Some(Rank::Moderator)), part("Members", None)],
        topics: topics.clone(),
        news: vec![
            Announced { title: "Friday session: two teams".into(), url: format!("{NIGHT_OWLS}/announcements/detail/4201"), about: "20 December - Ferris | 2 Comments".into(), html: html.into() },
            Announced { title: "New times in winter".into(), url: format!("{NIGHT_OWLS}/announcements/detail/4202"), about: "2 December - Nova | 0 Comments".into(), html: "We begin an hour earlier until March.".into() },
        ],
        news_total: 2,
        may_comment: true,
    };
    let small = |id, name: &str, url: &str, join: Join, members, summary: &str| Group { id, name: name.into(), url: url.into(), headline: name.into(), summary: summary.into(), avatar: art::capsule(413150), members, join, ..Default::default() };
    let runners = small(RUNNERS, "Any Percent Runners", "demo-runners", Join::Button("Request To Join".into()), 1204, "Fast runs of slow games.");
    let potters = small(POTTERS, "Cozy Potters", "demo-potters", Join::InviteOnly, 52, "Clay, tea and farming games.");
    out.extend([(OWLS, owls), (RUNNERS, runners), (POTTERS, potters)].into_iter().map(|(id, g)| Event::Hub(Response::Group { key: id.to_string(), result: Ok(g) })));

    let post = |id: u64, title: &str, ago: u64, kind, body: &str, talk: Option<&str>, likes, comments| GroupPost { title: title.into(), kind, time: now - ago, body: body.into(), url: format!("{NIGHT_OWLS}/announcements/detail/{id}"), talk: talk.map(String::from), likes, comments };
    let posts = vec![
        post(4201, "Friday session: two teams", 7 * day, EventKind::InGameEvent, "Friday at nine we start with two teams.\n\n[b]What to bring[/b]\n[list][*]A headset[*]Something warm to drink[/list]", Some(NEWS_TALK), 18, 2),
        post(4202, "New times in winter", 25 * day, EventKind::News, "We begin an hour earlier until March.", None, 5, 0),
    ];
    out.push(Event::Hub(Response::GroupPosts { group: OWLS, offset: 0, result: Ok(posts) }));

    let said = |id: u64, who: u64, name: &str, ago: u64, text: &str| Comment { id, author: BASE + who, name: name.into(), avatar: None, time: now - ago, html: text.into() };
    let comments = Comments { items: vec![said(4302, 101, "Nova", 7_200, "Good games last night!"), said(4301, 104, "Juniper", 2 * day, "Is there room for one more on Friday?")], total: 2 };
    out.extend([model::COMMENTS_PER_PAGE, 50].map(|count| Event::Hub(Response::GroupComments { group: OWLS, start: 0, count, result: Ok(comments.clone()) })));

    let forum_url = format!("{NIGHT_OWLS}/discussions/0/");
    let forums = vec![Forum { name: "General Discussions".into(), path: "groups/demo-night-owls/discussions/0/".into(), threads: 3 }, Forum { name: "Events and ideas".into(), path: "groups/demo-night-owls/discussions/1/".into(), threads: 0 }];
    let page = TopicPage { forum: "General Discussions".into(), total: 3, page_size: 15, topics, forums, new_topic: Some(form(None, &forum_url)), ..Default::default() };
    for path in ["groups/demo-night-owls/discussions/", "groups/demo-night-owls/discussions/0/"] {
        out.push(Event::Hub(Response::Topics { key: hub::topics_key(0, path, 1), result: Ok(page.clone()) }));
    }
    let ideas = TopicPage { forum: "Events and ideas".into(), total: 0, topics: Vec::new(), new_topic: Some(form(None, &format!("{NIGHT_OWLS}/discussions/1/"))), ..page };
    out.push(Event::Hub(Response::Topics { key: hub::topics_key(0, "groups/demo-night-owls/discussions/1/", 1), result: Ok(ideas) }));

    let wrote = |id: u64, who: u64, name: &str, ago: u64, text: &str| Post { id, author: BASE + who, name: name.into(), time: now - ago, html: text.replace('\n', "<br>"), raw: text.into(), ..Default::default() };
    let thread = |title: &str, op: Post, posts: Vec<Post>| Thread { title: title.into(), forum: "General Discussions".into(), forum_url: forum_url.clone(), total: posts.len() as u32, page_size: 15, reply: Some(target(op.id)), op, posts, ..Default::default() };
    let friday = vec![wrote(4111, 100, "Ferris", 9_000, "Portal 2, if we are four."), wrote(4112, 103, "Quartz", 7_000, "[quote=Ferris;4111]Portal 2, if we are four.[/quote]\nCount me in."), wrote(4113, 104, "Juniper", 5_400, "Anything but horror, please.")];
    for (url, t) in [
        (TALK.to_owned(), thread("Which co-op game on Friday?", wrote(4101, 101, "Nova", 12_000, "We need a game for [b]four[/b] people.\n\nWhat do you want to play?"), friday)),
        (format!("{NIGHT_OWLS}/discussions/0/4100/"), thread("Who we are and how we play", wrote(4100, 100, "Ferris", 40 * day, "Be kind, be late."), vec![])),
        (format!("{NIGHT_OWLS}/discussions/0/4102/"), thread("Lost my mug during the last session", wrote(4102, 103, "Quartz", 3 * day, "It is blue."), vec![])),
        (NEWS_TALK.to_owned(), thread("Friday session: two teams", wrote(4201, 100, "Ferris", 7 * day, "Friday at nine we start with two teams."), vec![wrote(4211, 101, "Nova", 6 * day, "I take the second team."), wrote(4212, 102, "Pixel", 5 * day, "See you there.")])),
    ] {
        out.push(Event::Hub(Response::Thread { key: hub::thread_key(&url, 1), result: Ok(t) }));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn open() -> (Community, client::State) {
        let all = events(1_800_000_000);
        let mut state = client::State { steam_id: ME, ..Default::default() };
        all.iter().for_each(|e| state.apply(e));
        (Community::new(&all), state)
    }

    #[test]
    fn what_is_written_in_the_demo_stands_there() {
        let (mut own, mut state) = open();
        let ask = |own: &mut Community, state: &mut client::State, r: Request| own.answer(&r, 1_800_000_100).iter().for_each(|e| state.apply(e));
        ask(&mut own, &mut state, Request::Reply { thread_url: TALK.into(), target: target(4101), text: "Chess".into() });
        let key = hub::thread_key(TALK, 1);
        assert!(state.hub.threads.get(&key).is_none(), "it is read again");
        ask(&mut own, &mut state, Request::Thread { url: TALK.into(), page: 1, language: String::new() });
        assert_eq!(state.hub.threads.get(&key).unwrap().as_ref().unwrap().posts.last().unwrap().html, "Chess");
        // A new discussion can be opened, and it is in its forum.
        let (forum, to) = ("groups/demo-night-owls/discussions/1/", "0/groups/demo-night-owls/discussions/1/");
        let form = form(None, &format!("{NIGHT_OWLS}/discussions/1/"));
        ask(&mut own, &mut state, Request::NewTopic { key: to.into(), form, subject: "Chess".into(), text: "Who?".into(), subforum: None });
        let url = state.hub.posted[to].1.clone().unwrap();
        ask(&mut own, &mut state, Request::Topics { app_id: 0, forum: forum.into(), page: 1, language: String::new() });
        assert_eq!(state.hub.topics.get(&hub::topics_key(0, forum, 1)).unwrap().as_ref().unwrap().topics[0].url, url);
        assert!(!own.answer(&Request::Thread { url, page: 1, language: String::new() }, 0).is_empty());
        // On a public page nothing is pretended.
        ask(&mut own, &mut state, Request::Reply { thread_url: "https://steamcommunity.com/app/620/discussions/0/1/".into(), target: target(1), text: "x".into() });
        assert!(state.hub.posted["https://steamcommunity.com/app/620/discussions/0/1/"].1.is_err());
    }

    #[test]
    fn an_invitation_can_be_taken_and_a_group_left() {
        let (mut own, mut state) = open();
        assert_eq!(crate::builtin::hub::group::invitations(&state), [RUNNERS, POTTERS]);
        for (request, place) in [
            (Request::AnswerGroupInvite { group: RUNNERS, accept: false }, None),
            (Request::JoinGroup { group: RUNNERS, key: "demo-runners".into() }, Some(Clan::PendingApproval)),
            (Request::AnswerGroupInvite { group: POTTERS, accept: true }, Some(Clan::Member)),
            (Request::LeaveGroup { group: OWLS }, None),
        ] {
            let group = match &request {
                Request::AnswerGroupInvite { group, .. } | Request::JoinGroup { group, .. } | Request::LeaveGroup { group } => *group,
                _ => unreachable!(),
            };
            own.answer(&request, 0).iter().for_each(|e| state.apply(e));
            assert_eq!(state.clans.get(&group).copied(), place);
        }
    }
}
