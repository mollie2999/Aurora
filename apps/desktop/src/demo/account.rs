//! What the demo account has that can be spent or given up: Steam Points, items
//! of the Points Shop, cards and free games. Everything is acted out here.

use client::once::{Gift, Miss, OwnedItem};
use client::{Command, Event};
use model::{AppId, Badge, Badges, Card, CardBadge, CardSet, Craft, CraftGift, Crafted, art};
use std::collections::BTreeSet;
use store::points::{RewardItem, class};

/// The set with every card, some of them more than once.
const FULL: AppId = 620;

pub struct Account {
    me: u64,
    points: u64,
    items: BTreeSet<(AppId, u32)>,
    gift: bool,
    /// The levels of the badge of [`FULL`].
    level: u32,
}

impl Account {
    pub fn new(me: u64) -> Self {
        Self { me, points: 12_340, items: BTreeSet::new(), gift: false, level: 1 }
    }

    /// The events at the start of the demo.
    pub fn events(&self) -> Vec<Event> {
        vec![Event::Badges { steam_id: self.me, order: Default::default(), page: 1, result: Ok(self.badges()) }, self.set(), self.stardew()]
    }

    pub fn answer(&mut self, cmd: &Command, now: u64) -> Vec<Event> {
        match cmd {
            Command::LoadPointsBalance => vec![Event::PointsBalance(Ok(self.points))],
            Command::LoadRewardApps => vec![Event::RewardApps(Ok(vec![440, 570, 620, 730, 413150, 1145360, 1675200, 5612210]))],
            Command::LoadOwnedItems { apps } => vec![self.owned(apps)],
            Command::BuyReward(order) => {
                self.points = self.points.saturating_sub(order.cost);
                self.items.extend(&order.gives);
                let apps: Vec<AppId> = order.gives.iter().map(|g| g.0).collect();
                vec![Event::PointsBalance(Ok(self.points)), self.owned(&apps), Event::RewardBought { defid: order.defid, result: Ok(()) }]
            }
            Command::LoadGift { .. } => vec![Event::Gift { taken: false, result: Ok(self.today(now)) }],
            Command::TakeGift { .. } => {
                let taken = std::mem::replace(&mut self.gift, true);
                self.items.insert((1880140, 1));
                vec![self.owned(&[1880140]), Event::Gift { taken: true, result: if taken { Err(Miss::Refused(29)) } else { Ok(self.today(now)) } }]
            }
            Command::EquipReward { id, .. } => vec![Event::RewardEquipped { id: *id, result: Ok(()) }],
            Command::GiveUpGame { app_id } => vec![Event::GameGivenUp { app_id: *app_id, result: Ok(()) }],
            Command::LoadBadges { steam_id, order, page, .. } if *steam_id == self.me => {
                let mut badges = Badges { order: *order, ..self.badges() };
                if *order == model::BadgeOrder::Name {
                    badges.items.sort_by(|a, b| model::cmp_ignore_case(&a.title, &b.title));
                }
                vec![Event::Badges { steam_id: self.me, order: *order, page: *page, result: Ok(badges) }]
            }
            Command::LoadCardSet { steam_id, app_id: FULL, foil: false, .. } if *steam_id == self.me => vec![self.set()],
            Command::LoadCardSet { steam_id, app_id: 413150, foil: false, .. } if *steam_id == self.me => vec![self.stardew()],
            Command::CraftBadge { app_id: FULL, foil: false, craft } => {
                self.level += craft.levels;
                let gift = |label: &str, title: &str, about: &str, app, rarity| CraftGift { label: label.into(), title: title.into(), about: about.into(), image: art::header(app), rarity };
                let badge = Crafted {
                    name: "Test Subject".into(),
                    icon: art::header(FULL),
                    game: "Portal 2 Badge".into(),
                    xp: (self.level * 100).to_string(),
                    time: now,
                    level: Some(19),
                    gifts: vec![gift("Emoticon", ":cube:", "Portal 2 Emoticon", FULL, 1), gift("Profile background", "Chamber 19", "Portal 2 Profile Background", FULL, 2)],
                };
                vec![Event::BadgeCrafted { app_id: FULL, foil: false, result: Ok(badge) }]
            }
            Command::CraftBadge { app_id, foil, .. } => vec![Event::BadgeCrafted { app_id: *app_id, foil: *foil, result: Err(Miss::Refused(0)) }],
            _ => Vec::new(),
        }
    }

    fn owned(&self, apps: &[AppId]) -> Event {
        let items = self.items.iter().filter(|i| apps.contains(&i.0)).map(|i| -> OwnedItem { (i.0, i.1, u64::from(i.0) << 20 | u64::from(i.1)) }).collect();
        Event::OwnedItems { apps: apps.to_vec(), result: Ok(items) }
    }

    fn today(&self, now: u64) -> Gift {
        let item = RewardItem { defid: 1, app_id: 1880140, class: class::STICKER, item_type: 1, name: "Sleepy Owl".into(), image: art::header(1145360), small: art::header(1145360), ..Default::default() };
        Gift { ready: !self.gift, next: now + 41_000, item: self.gift.then_some(item) }
    }

    fn badges(&self) -> Badges {
        let me = self.me;
        let badge = |title: &str, detail: &str, unlocked: &str, page: &str| Badge { title: title.into(), detail: detail.into(), unlocked: unlocked.into(), url: format!("https://steamcommunity.com/profiles/{me}/{page}"), ..Default::default() };
        let craft = if self.level == 1 { "Craft badge" } else { "" };
        Badges {
            level: 18,
            xp: "1,915 XP".into(),
            next: "85 XP to reach Level 19".into(),
            progress: 0.6,
            items: vec![
                Badge { craft: craft.into(), notes: vec!["31 hrs on record".into(), "No card drops remaining".into()], progress: "4 of 4 cards collected".into(), ..badge("Portal 2 Badge", &format!("Level {}, {} XP", self.level, self.level * 100), "Unlocked 12 Mar, 2024 @ 10:06pm", "gamecards/620/") },
                Badge {
                    notes: vec!["212 hrs on record".into()],
                    progress: "4 of 6 cards collected".into(),
                    cards: [2, 0, 1, 0, 3, 1].map(|n| (art::capsule(413150), n > 0)).into(),
                    ..badge("Stardew Valley Badge", "Level 2, 200 XP", "Unlocked 19 Dec, 2023 @ 7:41pm", "gamecards/413150/")
                },
                badge("Years of Service", "300 XP", "Unlocked 13 Feb, 2019 @ 9:15am", "badges/1"),
                badge("Community Leader", "100 XP", "Unlocked 14 Jun, 2021 @ 11:52am", "badges/2"),
                badge("Game Collector", "250 XP", "Unlocked 22 Jan, 2024 @ 4:30pm", "badges/13"),
            ],
            ..Default::default()
        }
    }

    fn set(&self) -> Event {
        let count = 4u32.saturating_sub(self.level);
        let card = |(i, name): (usize, &str)| Card { name: name.into(), count, series: format!("{} of 4, Series 1", i + 1), image: art::capsule(FULL), ..Default::default() };
        let craft = |label: &str, levels| Craft { label: label.into(), series: 1, levels };
        let all = if count > 1 { format!("Craft {count} levels") } else { String::new() };
        let badge = |name: &str, level: u32| CardBadge { name: name.into(), icon: Some(art::header(FULL)), level: format!("Level {level}, {} XP", level * 100), ..Default::default() };
        self.answer_with(FULL, CardSet {
            title: "Portal 2 Badge".into(),
            badge: Some(CardBadge { unlocked: "Unlocked 12 Mar, 2024 @ 10:06pm".into(), ..badge("I'm A Potato!", self.level) }),
            playtime: "31 hrs on record".into(),
            drops: "No card drops remaining".into(),
            cards: ["Chell", "Wheatley", "GLaDOS", "Atlas"].into_iter().enumerate().map(card).collect(),
            next: Some(badge("Test Subject", self.level + 1)),
            craft: [("Craft badge", 1), (all.as_str(), count)].into_iter().filter(|c| !c.0.is_empty() && count > 0).map(|c| craft(c.0, c.1)).collect(),
            ..Default::default()
        })
    }

    fn stardew(&self) -> Event {
        let card = |(i, (name, count)): (usize, (&str, u32))| Card { name: name.into(), count, series: format!("{} of 6, Series 1", i + 1), image: art::header(413150), market: if count == 0 { format!("https://steamcommunity.com/market/listings/753/413150-{name}") } else { String::new() } };
        self.answer_with(413150, CardSet {
            title: "Stardew Valley Badge".into(),
            badge: Some(CardBadge { name: "Farmhand".into(), icon: None, level: "Level 2, 200 XP".into(), unlocked: "Unlocked 19 Dec, 2023 @ 7:41pm".into() }),
            playtime: "212 hrs on record".into(),
            drops: "No card drops remaining".into(),
            cards: [("Abigail", 2), ("Linus", 0), ("Shane", 1), ("Krobus", 0), ("Pierre's Shop", 3), ("Spring Festival", 1)].into_iter().enumerate().map(card).collect(),
            ..Default::default()
        })
    }

    fn answer_with(&self, app_id: AppId, set: CardSet) -> Event {
        Event::CardSet { steam_id: self.me, app_id, foil: false, result: Ok(set) }
    }
}
