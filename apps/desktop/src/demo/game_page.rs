//! What the pages of games show in the demo: invented friends' times, cards,
//! DLC, screenshots and activity, the same for every game. The pictures are
//! the store's pictures of games.

use client::Event;
use client::game_page::{Activity, ActivityEntry, GameActivity, GameBadge, GameCard, GameDlc, Gameplay, Part, PlayTime};
use client::hub::FileEntry;
use client::ingame::LocalScreenshot;
use model::{Achievement, AppId, AppReview, OwnedApp, SteamId, art};

const DAY: u64 = 86_400;
/// The first of the demo's friends: Ferris, then Nova, Pixel, Quartz, Juniper, Marlow.
const FRIENDS: SteamId = super::BASE + 100;
const GAMES: [AppId; 7] = [1145360, 413150, 620, 292030, 570, 440, 730];

/// Two DLC you own for a game, for the list of owned apps.
pub fn owned_dlc(game: &OwnedApp, now: u64) -> [OwnedApp; 2] {
    [(1, "Soundtrack", 40), (2, "Supporter Pack", 9)].map(|(n, name, days_ago)| OwnedApp {
        app_id: game.app_id * 10 + n,
        name: format!("{} - {name}", game.name),
        kind: "dlc".into(),
        parent: Some(game.app_id),
        store_assets: true,
        acquired_at: Some(now - days_ago * DAY),
        ..Default::default()
    })
}

pub fn achievements(app: AppId, now: u64) -> Vec<Achievement> {
    // Hades has these four on the page that compares achievements too.
    let hades = [
        ("Escaped Tartarus", "Clear Tartarus for the first time.", 1, 92.1),
        ("Is There No Escape?", "Escape the Underworld for the first time.", 96, 64.3),
        ("Friends Forever", "Gain the trust of every one of Zagreus's friends.", 0, 18.4),
        ("Secret", "", 0, 7.9),
    ];
    let any = [
        ("First Steps", "Finish the opening chapter.", 400, 88.7),
        ("Night Owl", "Play past midnight three days in a row.", 30, 41.2),
        ("Collector", "Find 50 items.", 170, 37.5),
        ("No Map Needed", "Reach the end of a chapter without opening the map.", 260, 9.4),
        ("Good Company", "Finish a chapter with a friend.", 310, 52.8),
        ("Unshaken", "Win a fight without taking damage.", 380, 23.6),
        ("Completionist", "Find every item in the game.", 0, 4.1),
        ("Speed Runner", "Finish the game in under six hours.", 0, 2.7),
        ("Old Friends", "Meet everyone who can be met.", 0, 15.9),
        ("Turn Back Now", "Refuse the last offer.", 0, 12.3),
        ("Where It Began", "", 0, 6.2),
    ];
    hades
        .into_iter()
        .take(if app == 1145360 { 4 } else { 0 })
        .chain(any)
        .enumerate()
        .map(|(i, (name, description, hours_ago, global_percent))| Achievement {
            name: name.into(),
            description: description.into(),
            icon: art::capsule(GAMES[i % GAMES.len()]),
            icon_gray: art::capsule(GAMES[i % GAMES.len()]),
            hidden: description.is_empty(),
            unlocked: hours_ago > 0,
            unlock_time: if hours_ago > 0 { now - hours_ago * 3600 } else { 0 },
            global_percent,
        })
        .collect()
}

/// The friends who have a game or want it.
pub fn friends(app: AppId) -> Event {
    let time = |friend, recent, total| PlayTime { steam_id: FRIENDS + friend, recent, total };
    let friends = Gameplay {
        in_game: vec![time(0, 410, 5_460), time(1, 95, 1_230)],
        played_recently: vec![time(2, 640, 12_400), time(3, 85, 4_210)],
        played_ever: vec![time(4, 0, 3_120)],
        owns: vec![time(5, 0, 0)],
        in_wishlist: vec![time(6, 0, 0), time(7, 0, 0)],
    };
    Event::GamePage { steam_id: super::ME, app_id: app, part: Part::Friends(friends) }
}

/// Everything a page shows, as the session sends it.
pub fn events(app: AppId, now: u64) -> Vec<Event> {
    let cards = ["Guardian", "Wanderer", "The Smith", "Old Harbour", "Lanterns", "Last Light"];
    let badge = GameBadge {
        level: 1,
        max_level: 5,
        xp: 100,
        maxed: false,
        name: "Newcomer".into(),
        icon: art::capsule(app),
        next_name: "Regular".into(),
        next_xp: 200,
        cards: cards
            .iter()
            .zip(GAMES)
            .zip([2, 1, 0, 1, 1, 0])
            .map(|((title, game), owned)| GameCard { title: (*title).into(), image: art::capsule(game), artwork: art::hero(game), market_name: String::new(), owned })
            .collect(),
    };
    let dlc = |n, name: &str, picture, released, price: &str, full: Option<&str>, discount| GameDlc {
        app_id: app * 10 + n,
        name: name.into(),
        picture,
        released: now - released * DAY,
        price: Some(price.into()),
        full_price: full.map(String::from),
        discount,
        ..Default::default()
    };
    let dlc = vec![
        dlc(1, "Soundtrack", art::hero(app), 700, "$9.99", None, 0),
        dlc(2, "Supporter Pack", art::capsule(app), 650, "$4.99", None, 0),
        dlc(3, "The Long Winter", art::header(app), 20, "$14.99", None, 0),
        dlc(4, "Workshop Tools", art::hero(app), 200, "$3.99", Some("$7.99"), 50),
        dlc(5, "Digital Artbook", art::capsule(app), 690, "$5.99", None, 0),
    ];
    // One game without any.
    let shots = (0..if app == 413_150 { 0 } else { 5u64 })
        .map(|i| LocalScreenshot { path: art::hero(GAMES[i as usize]).into(), thumb: None, name: format!("{}.jpg", i + 1), modified: now - 3 * DAY - i * 5_000 })
        .collect();
    let mut out = vec![Event::Achievements { steam_id: super::ME, app_id: app, result: Ok(achievements(app, now)) }, friends(app)];
    out.extend(
        [Part::Badge(Some(badge)), Part::Dlc(dlc), Part::Screenshots(shots), Part::Activity(activity(app, now))]
            .map(|part| Event::GamePage { steam_id: super::ME, app_id: app, part }),
    );
    out
}

fn activity(app: AppId, now: u64) -> GameActivity {
    let entry = |friend, time, what| ActivityEntry { person: FRIENDS + friend, time, what };
    let unlocked = |names: std::ops::Range<usize>, time| {
        let list = achievements(app, now).into_iter().skip(names.start).take(names.len());
        Activity::Achievements(list.map(|a| Achievement { unlocked: true, unlock_time: time, ..a }).collect())
    };
    let shot = |n: usize, title: &str| FileEntry {
        id: n as u64 + 1,
        app_id: app,
        title: title.into(),
        preview: Some(art::hero(GAMES[n])),
        image: Some(art::hero(GAMES[n])),
        votes_up: 4 + n as u32,
        comments: n as u32,
        ..Default::default()
    };
    let review = AppReview {
        author: FRIENDS + 2,
        minutes_played: 12_400,
        minutes_at_review: 9_800,
        recommended: true,
        text: "I meant to play for an hour. It was light outside when I looked up.".into(),
        created: now - 6 * DAY,
        helpful: 11,
        ..Default::default()
    };
    GameActivity {
        entries: vec![
            entry(0, now - 2 * 3600, unlocked(0..5, now - 2 * 3600)),
            entry(3, now - 5 * 3600, Activity::Status("Anyone up for a round tonight?".into())),
            entry(2, now - DAY, Activity::Screenshots(vec![shot(0, "Made it"), shot(2, ""), shot(3, "This view")])),
            entry(1, now - 2 * DAY, Activity::FirstPlayed),
            entry(1, now - 2 * DAY - 900, Activity::AddedToLibrary),
            entry(2, now - 6 * DAY, Activity::Reviewed(review)),
        ],
        older: Some(now - 6 * DAY - 1),
    }
}

/// What "load more" brings: the end of the activity.
pub fn older_activity(app: AppId, before: u64) -> Event {
    let entries = vec![
        ActivityEntry { person: FRIENDS + 4, time: before - 4 * DAY, what: Activity::AddedToWishlist },
        ActivityEntry { person: FRIENDS + 3, time: before - 9 * DAY, what: Activity::FirstPlayed },
    ];
    Event::GamePage { steam_id: super::ME, app_id: app, part: Part::OlderActivity { before, page: GameActivity { entries, older: None } } }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_block_of_a_page_has_something_to_show() {
        let now = 1_800_000_000;
        let mut state = client::State::default();
        super::super::events(&local::LocalState::default()).iter().for_each(|e| state.apply(e));
        for app in [620, 1938090] {
            events(app, now).iter().for_each(|e| state.apply(e));
            let friends = state.friends_of_game(app);
            // Ferris is playing Portal 2 in the demo, and nobody the other game.
            assert_eq!(friends.playing.len(), usize::from(app == 620));
            assert!(friends.recent.len() >= 3 && !friends.earlier.is_empty() && !friends.own.is_empty());
            let dlc = state.game_dlc(app);
            assert_eq!((dlc.iter().filter(|d| d.owned).count(), dlc.len()), (2, 5));
            let page = &state.game_pages[&app];
            assert_eq!(page.badge.as_ref().unwrap().missing(), 2);
            assert!(!page.screenshots.as_ref().unwrap().is_empty());
            let Some(Ok(list)) = state.achievement_list.get(&app) else { panic!("no achievements") };
            let (unlocked, locked) = model::achievements_by_state(list);
            assert!(unlocked.len() > 5 && locked.len() > 4);

            let have = page.activity.as_ref().unwrap();
            let (count, before) = (have.entries.len(), have.older.unwrap());
            assert!(have.entries.is_sorted_by_key(|e| std::cmp::Reverse(e.time)));
            state.apply(&older_activity(app, before));
            let have = state.game_pages[&app].activity.as_ref().unwrap();
            assert_eq!((have.entries.len(), have.older), (count + 2, None));
        }
    }
}
