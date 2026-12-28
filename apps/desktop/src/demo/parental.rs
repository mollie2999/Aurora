//! Made-up limits for the demo: `--family-view=pin` for an account with a PIN
//! (1234), `child` for one in a Steam Family, `late` for a child without any
//! time left, `license` for a lock of the local network, `unreadable` for limits
//! that Aurora can't read.

use super::BASE;
use client::parental::{Guard, clock};
use client::{Command, Event};
use model::parental::*;
use model::{AppId, OwnedApp};
use std::collections::HashMap;

pub struct Limits {
    pub guard: Guard,
    apps: Vec<OwnedApp>,
}

/// The games that the made-up family allows.
const ALLOWED: [AppId; 4] = [620, 413150, 105600, 1145360];

impl Limits {
    pub fn new(args: impl Iterator<Item = String>, initial: &[Event]) -> Self {
        let me = BASE + 1;
        let games = Some(ALLOWED.map(|id| (id, true)).into_iter().collect::<HashMap<_, _>>());
        let features = Feature::Profile.bit() | Feature::News.bit();
        let child = Settings { features, apps: games.clone(), days: Some([Day { minutes: 90, ..Day::FREE }; 7]), ..Default::default() };
        let guard = match args.filter_map(|a| a.strip_prefix("--family-view=").map(String::from)).next().as_deref() {
            Some("pin") => Guard::invented(me, Some(Settings { features, apps: games, ..Default::default() }), Some("1234")),
            Some("child") => Guard::invented(me, Some(child), None),
            Some("late") => Guard::invented(me, Some(Settings { days: Some([Day { minutes: 0, ..Day::FREE }; 7]), ..child }), None),
            Some("license") => Guard::invented(me, Some(Settings { site_license: true, ..child }), Some("1234")),
            Some("unreadable") => Guard::invented(me, None, None),
            _ => Guard::default(),
        };
        let apps = initial.iter().find_map(|e| if let Event::Apps(apps) = e { Some(apps.clone()) } else { None }).unwrap_or_default();
        Self { guard, apps }
    }

    /// The limits, and the library as far as they allow it.
    pub fn events(&self) -> [Event; 2] {
        let now = self.guard.now();
        [Event::Parental(now.clone()), Event::Apps(self.apps.iter().filter(|a| !client::parental::hides(now, a)).cloned().collect())]
    }

    /// What the engine would say to `cmd`. `None`: it is for the rest of the demo.
    pub fn answer(&mut self, cmd: &Command) -> Option<Vec<Event>> {
        if let Some((why, tell)) = self.guard.refuses(cmd, clock(0)) {
            self.guard.put_off(cmd.clone());
            return Some(tell.then_some(Event::ParentalBlocked(why)).into_iter().collect());
        }
        Some(match cmd {
            Command::UnlockParental(pin) => match self.guard.unlock(pin) {
                Ok(_) => self.events().into_iter().chain([Event::ParentalUnlocked(Ok(()))]).collect(),
                Err(why) => vec![Event::ParentalUnlocked(Err(why))],
            },
            Command::LockParental => {
                self.guard.lock();
                self.events().into()
            }
            Command::ReadParental => vec![Event::Parental(self.guard.now().clone())],
            Command::AskForFeature(feature) => vec![Event::FeatureAskedFor { feature: *feature, result: Ok(()) }],
            Command::AskForPlaytime => vec![Event::PlaytimeAskedFor(Ok(()))],
            Command::LoadFamilyActivity { family_id, .. } => vec![Event::FamilyActivity { family_id: *family_id, activity: activity(clock(0).now) }],
            _ => return None,
        })
    }
}

fn activity(now: u64) -> FamilyActivity {
    const DAY: u64 = 86_400;
    let (me, ferris, nova) = (BASE + 1, BASE + 100, BASE + 101);
    let played = |steam_id, app_id, days_ago: u64, minutes: u64| FamilyPlaytime { steam_id, app_id, last: now - days_ago * DAY, seconds: minutes * 60 };
    let asked = |id, days_ago: u64, what, answer| FamilyRequest { id, from: nova, asked: now - days_ago * DAY, what, answer };
    let hades = Wanted::Purchase { articles: vec![model::Article::Package(1)], names: vec!["Hades II".into()] };
    FamilyActivity {
        playtime: Some(Ok(vec![played(me, 1145360, 1, 2_140), played(nova, 413150, 0, 1_310), played(ferris, 620, 2, 560), played(nova, 292030, 3, 245), played(me, 620, 9, 95)])),
        requests: Some(Ok(vec![
            asked(3, 0, hades, None),
            asked(2, 2, Wanted::Playtime, Some(Answer { by: me, when: now - 2 * DAY, approved: Some(true) })),
            asked(1, 6, Wanted::Features(Feature::Friends.bit() | Feature::Community.bit()), Some(Answer { by: ferris, when: now - 5 * DAY, approved: Some(false) })),
        ])),
    }
}
