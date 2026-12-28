//! What Steam's profile page adds for the demo account: level, badges, counts,
//! groups, friends by level, showcases and comments.

use super::{BASE, ME};
use client::Event;
use i18n::t;
use model::{Comment, PageBadge, PageCount, PageFriend, PageGroup, ProfilePage, RecentGame, Showcase, ShowcaseFile, ShowcaseSlot, art, showcase};

pub(super) fn events(now: u64) -> Vec<Event> {
    let badge = |name: &str, detail: &str, app| PageBadge { name: name.into(), detail: detail.into(), icon: art::header(app), url: format!("https://steamcommunity.com/profiles/{ME}/gamecards/{app}/") };
    let count = |key: &str, label: &str, count| PageCount { key: key.into(), label: label.into(), count, url: format!("https://steamcommunity.com/profiles/{ME}/{key}/") };
    let friend = |i: u64, name: &str, status: &str, line: &str, level| PageFriend { steam_id: BASE + 100 + i, name: name.into(), avatar: Some(art::avatar(None)), status: status.into(), lines: line.split('\n').map(String::from).collect(), level };
    let group = |name: &str, members: &str, app| PageGroup { name: name.into(), url: super::groups::NIGHT_OWLS.into(), avatar: Some(art::header(app)), members: members.into() };
    let game = |app_id, name: &str, hours: &str, last: &str, done: u32, all: u32| RecentGame {
        app_id,
        name: name.into(),
        details: vec![hours.into(), last.into()],
        achievements: format!("{done} / {all}"),
        progress: done as f32 / all as f32,
        ..Default::default()
    };
    let page = ProfilePage {
        level: Some(27),
        featured_badge: Some(badge("Farmhand", "200 XP", 413150)),
        status: "online".into(),
        badges: vec![badge("Farmhand", "Level 2, 200 XP", 413150), badge("Shade", "Level 1, 100 XP", 1145360), badge("Test Subject", "Level 1, 100 XP", 620), badge("Witcher", "Level 3, 300 XP", 292030)],
        counts: vec![
            count("badges", t!("Badges"), Some(4)),
            count("games", t!("Games"), Some(1204)),
            count("inventory", t!("Inventory"), None),
            count("screenshots", t!("Screenshots"), Some(144)),
            count("videos", t!("Videos"), None),
            count("workshop", t!("Workshop items"), Some(4)),
            count("reviews", t!("Reviews"), Some(3)),
            count("guides", t!("Guides"), Some(1)),
            count("artwork", t!("Artwork|steam"), Some(9)),
            count("groups", t!("Groups"), Some(2)),
            count("friends", t!("Friends|steam"), Some(6)),
        ],
        groups: vec![group("Night Owls", "1,204 members", 1145360), group("Cozy Farmers", "52,310 members", 413150)],
        friends: vec![friend(0, "Ferris", "in-game", "In-Game\nPortal 2", 73), friend(1, "Nova", "in-game", "In-Game\nDota 2", 58), friend(3, "Quartz", "online", "Online", 41), friend(2, "Pixel", "offline", "Last online 2 days ago", 12)],
        recent_playtime: "10.1 h".into(),
        recent: vec![game(1145360, "Hades", "45.2 h", "26 Dec", 31, 49), game(413150, "Stardew Valley", "156.7 h", "25 Dec", 22, 49), game(570, "Dota 2", "1,204.5 h", "24 Dec", 1, 1)],
        theme: "Midnight".into(),
        ..Default::default()
    };
    let picture = |id, title: &str, app_id| ShowcaseSlot { app_id, file: Some(ShowcaseFile { id, title: title.into(), image: Some(art::hero(app_id)), app_id }), ..Default::default() };
    let showcases = vec![
        Showcase { kind: showcase::ARTWORK, slots: vec![picture(1, "The house of Hades", 1145360), picture(2, "Chamber", 620)], ..Default::default() },
        Showcase {
            kind: showcase::CUSTOM_TEXT,
            slots: vec![ShowcaseSlot { title: "About me".into(), notes: "I collect indie games and finish about a third of them.\n[b]Co-op:[/b] evenings, most days.\n[b]Trades:[/b] cards only.".into(), ..Default::default() }],
            ..Default::default()
        },
    ];
    let comment = |id, i: u64, name: &str, days: u64, html: &str| Comment { id, author: BASE + 100 + i, name: name.into(), avatar: Some(art::avatar(None)), time: now - days * 86_400, html: html.into() };
    let comments = model::Comments { items: vec![comment(1, 0, "Ferris", 1, "Great run last night!"), comment(2, 1, "Nova", 9, "+rep, fast trade"), comment(3, 3, "Quartz", 40, "Happy holidays")], total: 14 };
    vec![
        Event::ProfilePage { steam_id: ME, result: Ok(page) },
        Event::Showcases { steam_id: ME, result: Ok(showcases) },
        Event::Comments { steam_id: ME, result: Ok(comments) },
    ]
}
