//! Family View, and the limits that a Steam Family sets for a child: what is
//! closed, which games are allowed and how long they may run.
//!
//! The rules are those of the Steam client. A game that the list of allowed
//! games doesn't name is closed, and after the PIN nothing is.

use crate::{AppId, Article, SteamId};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

/// A part of Steam that can be closed. The numbers are Steam's.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Feature {
    Store = 1,
    Community = 2,
    Profile = 3,
    /// Friends, chat and groups.
    Friends = 4,
    News = 5,
    Trading = 6,
    Settings = 7,
    Console = 8,
    /// Pages that aren't Steam's.
    Browser = 9,
    Setup = 10,
    /// Closed as long as any limit applies, and nobody can be asked for it.
    Always = 15,
}

impl Feature {
    /// What a family can open for a child.
    pub const ALL: [Feature; 10] = [
        Feature::Store, Feature::Community, Feature::Profile, Feature::Friends, Feature::News, Feature::Trading, Feature::Settings, Feature::Console,
        Feature::Browser, Feature::Setup,
    ];

    pub fn bit(self) -> u32 {
        1 << self as u32
    }
}

/// How a closed part can be opened.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reason {
    /// With the PIN of Family View.
    Pin,
    /// By an adult of the family, who can be asked.
    Ask,
    /// By nobody here: a server of the local network has closed it.
    SiteLicense,
    /// Aurora knows that there are limits, and could not read them.
    Unreadable,
}

/// When games may run on one day of the week.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Day {
    /// One bit for each half hour of the day, the first one from midnight on.
    pub windows: u64,
    pub minutes: u32,
}

impl Day {
    /// Minutes of a day. Steam writes this for a day without a limit.
    pub const WHOLE: u32 = 1440;
    pub const FREE: Day = Day { windows: (1 << 48) - 1, minutes: Day::WHOLE };

    fn open(self, minute: u32) -> bool {
        self.windows >> (minute / 30) & 1 == 1
    }
}

/// The time on the clock of this computer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Clock {
    /// Seconds since 1970.
    pub now: u64,
    /// 0 is Sunday.
    pub day: u32,
    /// Minutes since midnight.
    pub minute: u32,
}

/// Why games may not run now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutOfTime {
    /// The minutes of today are used up.
    Minutes,
    /// They may not run at this time of the day.
    Window,
}

/// What was refused because of the limits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Blocked {
    Part(Feature),
    /// This game is not allowed.
    App(AppId),
    /// This game is, but not now.
    Time(AppId, OutOfTime),
}

/// Why the PIN didn't open Family View.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BadPin {
    Wrong,
    /// It was wrong too many times: not before the next start of Aurora.
    TooMany,
    /// Steam has to look at it, and there is no connection.
    Offline,
}

/// The settings of an account, as its family or its owner made them.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Settings {
    /// The parts that are open, one bit each.
    pub features: u32,
    /// More parts that are open until a time.
    pub more_features: (u32, u64),
    /// Whether each game that was decided about is allowed. `None`: all are.
    pub apps: Option<HashMap<AppId, bool>>,
    /// Programs that are always allowed and take no time.
    pub utilities: HashSet<AppId>,
    /// There is a PIN.
    pub pin: bool,
    pub site_license: bool,
    /// The seven days from Sunday on, if the time is limited.
    pub days: Option<[Day; 7]>,
    /// What applies instead of any of them until a time.
    pub day_until: Option<(Day, u64)>,
    /// Kinds of content, by Steam's numbers, that the store and the community
    /// leave out.
    pub no_store: Vec<u32>,
    pub no_community: Vec<u32>,
}

/// The limits of the signed-in account.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Parental {
    /// `None`: there are none, or they are [`Parental::unreadable`].
    pub settings: Option<Arc<Settings>>,
    pub unreadable: bool,
    /// The PIN was given.
    pub unlocked: bool,
    /// The account has limits or had some once.
    pub ever: bool,
}

/// SteamVR, what belongs to Steam itself, and the numbers from the middle on,
/// which are those of games that aren't Steam's. No list names these, so Steam
/// limits only their time.
fn never_listed(app: AppId) -> bool {
    matches!(app, 0 | 7 | 750..=799 | 250820 | 330050 | 358510 | 366490 | 0x8000_0000..)
}

impl Parental {
    /// There are limits, whether they apply now or not.
    pub fn enabled(&self) -> bool {
        self.unreadable || self.settings.is_some()
    }

    /// They apply now.
    pub fn locked(&self) -> bool {
        self.enabled() && !self.unlocked
    }

    /// Whether the PIN opens it, or an adult who is asked.
    pub fn reason(&self) -> Option<Reason> {
        match &self.settings {
            _ if !self.locked() => None,
            None => Some(Reason::Unreadable),
            Some(s) if s.site_license => Some(Reason::SiteLicense),
            Some(s) if s.pin => Some(Reason::Pin),
            Some(_) => Some(Reason::Ask),
        }
    }

    /// Why this part is closed. `None`: it is open.
    pub fn blocks(&self, feature: Feature, now: u64) -> Option<Reason> {
        let open = self.settings.as_ref().is_some_and(|s| {
            let more = if s.more_features.1 > now { s.more_features.0 } else { 0 };
            feature != Feature::Always && (s.features | more) & feature.bit() != 0
        });
        self.reason().filter(|_| !open)
    }

    /// The parts that are closed now, one bit each.
    pub fn closed(&self, now: u64) -> u32 {
        Feature::ALL.iter().chain([&Feature::Always]).filter(|f| self.blocks(**f, now).is_some()).fold(0, |bits, f| bits | f.bit())
    }

    /// The kinds of content that the store leaves out now.
    pub fn no_store(&self) -> &[u32] {
        self.settings.as_ref().filter(|_| self.locked()).map_or(&[], |s| &s.no_store)
    }

    /// Those that the community leaves out.
    pub fn no_community(&self) -> &[u32] {
        self.settings.as_ref().filter(|_| self.locked()).map_or(&[], |s| &s.no_community)
    }

    /// The game is not allowed. A game that nobody has decided about isn't.
    pub fn blocks_app(&self, app: AppId) -> bool {
        if !self.locked() || never_listed(app) {
            return false;
        }
        let Some(s) = &self.settings else { return true };
        !s.utilities.contains(&app) && s.apps.as_ref().is_some_and(|apps| !apps.get(&app).copied().unwrap_or(false))
    }

    /// The time that this program runs counts.
    pub fn counts(&self, app: AppId) -> bool {
        self.settings.as_ref().is_none_or(|s| !s.utilities.contains(&app))
    }

    fn day(&self, clock: Clock) -> Option<Day> {
        let settings = self.settings.as_ref().filter(|_| self.locked())?;
        let days = settings.days?;
        Some(settings.day_until.filter(|(_, until)| *until > clock.now).map_or(days[clock.day as usize % 7], |(day, _)| day))
    }

    /// What Steam is told when an adult is asked for more time.
    pub fn today(&self, clock: Clock) -> Day {
        self.day(clock).unwrap_or(Day::FREE)
    }

    /// Why a game may not run now, with `used` minutes of today gone.
    pub fn out_of_time(&self, clock: Clock, used: u32) -> Option<OutOfTime> {
        let day = self.day(clock)?;
        if day.minutes != Day::WHOLE && used >= day.minutes {
            return Some(OutOfTime::Minutes);
        }
        (!day.open(clock.minute)).then_some(OutOfTime::Window)
    }

    /// The minutes that games may still run. `None`: nothing ends them today or
    /// in the days after.
    pub fn minutes_left(&self, clock: Clock, used: u32) -> Option<u32> {
        let today = self.day(clock)?;
        if self.out_of_time(clock, used).is_some() {
            return Some(0);
        }
        let ends = (1..7 * 48).find(|step| {
            let minute = clock.minute / 30 * 30 + step * 30;
            let days = minute / Day::WHOLE;
            // Midnight belongs to the next day, which can have times of its own.
            let then = Clock { now: clock.now + 60 * u64::from(minute - clock.minute), day: clock.day + days, minute: minute % Day::WHOLE };
            self.day(then).is_some_and(|day| !day.open(then.minute))
        });
        let window = ends.map(|step| step * 30 - clock.minute % 30);
        let minutes = (today.minutes != Day::WHOLE).then(|| today.minutes - used);
        window.into_iter().chain(minutes).min()
    }
}

/// The addresses of Steam's website and the part that each belongs to. `*`
/// stands for a number or a name, `~` for the profile of the player. The longest
/// one that an address begins with counts.
const ADDRESSES: &[(&str, Option<Feature>)] = &{
    use Feature::*;
    [
        ("steamcommunity.com", Some(Community)),
        ("steamcommunity.com/profiles/*/", Some(Friends)),
        ("steamcommunity.com/id/*/", Some(Friends)),
        ("steamcommunity.com/gid/*", Some(Friends)),
        ("steamcommunity.com/groups/*", Some(Friends)),
        ("steamcommunity.com/games/*", Some(Friends)),
        ("steamcommunity.com/ogg/*", Some(Friends)),
        ("steamcommunity.com/chat", Some(Friends)),
        ("steamcommunity.com/friends/", Some(Friends)),
        ("steamcommunity.com/search/", Some(Friends)),
        ("steamcommunity.com/profiles/*/stats/", Some(Community)),
        ("steamcommunity.com/profiles/*/achievements/", Some(Community)),
        ("steamcommunity.com/profiles/*/games", Some(Community)),
        ("steamcommunity.com/profiles/*/recommended/", Some(Community)),
        ("steamcommunity.com/profiles/*/mysharedfiles/", Some(Community)),
        ("steamcommunity.com/profiles/*/inventory/", Some(Profile)),
        ("steamcommunity.com/profiles/*/tradeoffers", Some(Trading)),
        ("steamcommunity.com/profiles/*/notifications", None),
        ("steamcommunity.com/trade/", Some(Trading)),
        ("steamcommunity.com/tradeoffer/", Some(Trading)),
        ("steamcommunity.com/market/eligibilitycheck", Some(Profile)),
        ("steamcommunity.com/actions/RedeemGift", Some(Store)),
        ("steamcommunity.com/news/client", None),
        ("steamcommunity.com/groups/SteamClientBeta", None),
        ("steamcommunity.com/linkfilter/?url=", None),
        // How chats and the community lead to other sites today. Not in Steam's list.
        ("steamcommunity.com/linkfilter/?u=", Some(Browser)),
        ("steamcommunity.com/~/", Some(Profile)),
        ("steamcommunity.com/~/home/", Some(Friends)),
        ("steamcommunity.com/~/friends", Some(Friends)),
        ("steamcommunity.com/~/recommended/", Some(Community)),
        ("steamcommunity.com/~/myworkshopfiles/", Some(Community)),
        ("steamcommunity.com/~/tradeoffers", Some(Trading)),
        ("store.steampowered.com", Some(Store)),
        ("checkout.steampowered.com", Some(Store)),
        ("store.steampowered.com/news", Some(News)),
        ("store.steampowered.com/recommended/ajaxgetrecommendation", Some(Community)),
        ("store.steampowered.com/broadcast/", Some(Community)),
        ("store.steampowered.com/account/", Some(Profile)),
        ("store.steampowered.com/gifts/", Some(Profile)),
        ("store.steampowered.com/account/registerkey", Some(Store)),
        ("store.steampowered.com/account/redeemwalletcode", Some(Store)),
        ("store.steampowered.com/account/preferences#CommunityContentPreferences", Some(Store)),
        ("store.steampowered.com/account/supportmessages", None),
        ("store.steampowered.com/account/claimentitlements", None),
        ("store.steampowered.com/account/familymanagement", None),
        ("store.steampowered.com/join/", None),
        ("store.steampowered.com/marketingmessages/", None),
        ("store.steampowered.com/events/clientpatchnotes", None),
        ("store.steampowered.com/news/app/593110", None),
        ("store.steampowered.com/legal", None),
        ("store.steampowered.com/subscriber_agreement", None),
        ("store.steampowered.com/privacy_agreement", None),
        ("store.steampowered.com/parental/", None),
        ("store.steampowered.com/parental/set", Some(Setup)),
        ("store.steampowered.com/parental/setcomplete", None),
        ("store.steampowered.com/video/watch/", None),
        ("store.steampowered.com/twofactor/", None),
        ("store.steampowered.com/phone/", None),
        ("help.steampowered.com", None),
        ("support.steampowered.com", None),
        ("controller.steampowered.com", None),
        ("steamvr.steampowered.com", None),
        ("link.steampowered.com", None),
        // It only passes sign-ins on. Not in Steam's list.
        ("login.steampowered.com", None),
    ]
};

/// Whether `url`, without its scheme, begins with one of [`ADDRESSES`].
fn begins(url: &str, pattern: &str) -> bool {
    // A last slash may be missing, as in Steam's own list.
    let pattern = pattern.strip_suffix('/').unwrap_or(pattern);
    let mut parts = pattern.split('*');
    let mut rest = match url.strip_prefix(parts.next().unwrap_or_default()) {
        Some(rest) => rest,
        None => return false,
    };
    for part in parts {
        let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
        match rest[end..].strip_prefix(part) {
            Some(after) if end > 0 => rest = after,
            _ => return false,
        }
    }
    // "steamcommunity.com.example" and "/newsletter" are something else, and so is
    // what has a port or a password, as in "steamcommunity.com:x@example.com".
    rest.is_empty() || pattern.ends_with('=') || rest.starts_with(['/', '?', '#', '&'])
}

/// The part of Steam that a page of the web belongs to, for the player `me`.
/// `None`: it is always open. The address has to be in its normal form: this
/// doesn't know that "/legal/../app/620" is the page of a game.
pub fn feature_of_url(url: &str, me: SteamId) -> Option<Feature> {
    let (scheme, rest) = url.split_once("://").unwrap_or(("", url));
    if !matches!(scheme.to_ascii_lowercase().as_str(), "http" | "https") {
        return Some(Feature::Browser);
    }
    // The host counts in any case of its letters, what is after it doesn't.
    let host = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let rest = rest[..host].to_ascii_lowercase() + &rest[host..];
    let mine = format!("steamcommunity.com/profiles/{me}");
    let own = rest.strip_prefix(&mine).filter(|after| after.is_empty() || after.starts_with(['/', '?', '#'])).map(|after| format!("steamcommunity.com/~{after}"));
    let own = own.or_else(|| rest.strip_prefix("steamcommunity.com/my/").map(|after| format!("steamcommunity.com/~/{after}")));
    // Everything on one's own profile has an entry that begins with it.
    let rest = own.unwrap_or(rest);
    ADDRESSES.iter().filter(|(pattern, _)| begins(&rest, pattern)).max_by_key(|(pattern, _)| pattern.len()).map_or(Some(Feature::Browser), |(_, feature)| *feature)
}

/// The part that a kind of notification belongs to, by Steam's number for it.
pub fn part_of_notification(kind: i32) -> Option<Feature> {
    match kind {
        // Comments and moderators.
        3 | 14 => Some(Feature::Community),
        // New items.
        4 => Some(Feature::Profile),
        // Requests and messages of friends.
        5 | 13 => Some(Feature::Friends),
        // Sales, the wishlist, playtests.
        6 | 8 | 28 => Some(Feature::Store),
        9 | 29 => Some(Feature::Trading),
        _ => None,
    }
}

/// What a child has asked an adult of the family for, or an adult has answered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FamilyRequest {
    pub id: u64,
    pub from: SteamId,
    /// Seconds since 1970.
    pub asked: u64,
    pub what: Wanted,
    pub answer: Option<Answer>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Wanted {
    /// What the store sells, and its names as far as they are known.
    Purchase { articles: Vec<Article>, names: Vec<String> },
    /// Parts of Steam, one bit each.
    Features(u32),
    Playtime,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Answer {
    pub by: SteamId,
    pub when: u64,
    /// `None`: it was taken back, or ended in another way.
    pub approved: Option<bool>,
}

/// How long somebody in the family has played a game.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FamilyPlaytime {
    pub steam_id: SteamId,
    pub app_id: AppId,
    /// Seconds since 1970.
    pub last: u64,
    pub seconds: u64,
}

/// What the family plays and asks for.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FamilyActivity {
    /// The longest one first. `Err`: Steam didn't tell.
    pub playtime: Option<Result<Vec<FamilyPlaytime>, String>>,
    /// The newest one first.
    pub requests: Option<Result<Vec<FamilyRequest>, String>>,
}

#[cfg(test)]
mod tests {
    use super::*;

    const ME: SteamId = 76561198000000001;
    /// 27 December 2026, a Sunday, 10:10 by this clock.
    const NOW: Clock = Clock { now: 1_798_366_200, day: 0, minute: 610 };

    fn limits(settings: Settings) -> Parental {
        Parental { settings: Some(Arc::new(settings)), ..Default::default() }
    }

    fn timed(day: Day) -> Settings {
        Settings { days: Some([day; 7]), ..Default::default() }
    }

    #[test]
    fn an_account_without_limits_is_free() {
        let free = Parental::default();
        assert!(!free.enabled() && !free.locked());
        assert!(Feature::ALL.iter().chain([&Feature::Always]).all(|f| free.blocks(*f, 0).is_none()));
        assert!(!free.blocks_app(620));
        assert_eq!((free.out_of_time(NOW, 9_999), free.minutes_left(NOW, 0)), (None, None));
    }

    #[test]
    fn each_part_is_closed_until_it_is_allowed() {
        // Every combination of open parts, for a PIN, a family and a site license.
        for open in 0..1u32 << 10 {
            let features = open << 1;
            for (settings, why) in [
                (Settings { features, pin: true, ..Default::default() }, Reason::Pin),
                (Settings { features, ..Default::default() }, Reason::Ask),
                (Settings { features, pin: true, site_license: true, ..Default::default() }, Reason::SiteLicense),
            ] {
                let mut p = limits(settings);
                for f in Feature::ALL {
                    assert_eq!(p.blocks(f, 0), (features & f.bit() == 0).then_some(why), "{f:?} with {features:b}");
                }
                assert_eq!(p.blocks(Feature::Always, 0), Some(why));
                p.unlocked = true;
                assert!(Feature::ALL.iter().chain([&Feature::Always]).all(|f| p.blocks(*f, 0).is_none()));
            }
        }
    }

    #[test]
    fn what_was_granted_for_a_time_closes_again() {
        let p = limits(Settings { more_features: (Feature::Store.bit(), 1_000), ..Default::default() });
        assert_eq!(p.blocks(Feature::Store, 999), None);
        assert_eq!(p.blocks(Feature::Store, 1_000), Some(Reason::Ask));
        assert_eq!(p.blocks(Feature::Friends, 999), Some(Reason::Ask));
    }

    #[test]
    fn unreadable_limits_close_everything() {
        let p = Parental { unreadable: true, ..Default::default() };
        assert!(Feature::ALL.iter().all(|f| p.blocks(*f, 0) == Some(Reason::Unreadable)));
        assert_eq!(p.closed(0), 0b1000_0111_1111_1110);
        assert_eq!(limits(Settings { features: Feature::Store.bit(), ..Default::default() }).closed(0), 0b1000_0111_1111_1100);
        assert_eq!(Parental { unlocked: true, ..p.clone() }.closed(0), 0);
        assert!(p.blocks_app(620));
    }

    #[test]
    fn a_game_nobody_decided_about_is_closed() {
        let apps = Some([(620, true), (440, false)].into());
        let mut p = limits(Settings { apps, utilities: [431960].into(), ..Default::default() });
        assert_eq!([620, 440, 730, 431960, 250820, 0, 7, 760, 0x8000_0001].map(|id| p.blocks_app(id)), [false, true, true, false, false, false, false, false, false]);
        assert!(p.counts(620) && !p.counts(431960));
        p.unlocked = true;
        assert!(!p.blocks_app(440));
        // Without a list all games are allowed.
        assert!(!limits(Settings::default()).blocks_app(440));
    }

    #[test]
    fn minutes_and_hours_end_a_day() {
        let hour = limits(timed(Day { minutes: 60, ..Day::FREE }));
        assert_eq!((hour.out_of_time(NOW, 59), hour.minutes_left(NOW, 59)), (None, Some(1)));
        assert_eq!((hour.out_of_time(NOW, 60), hour.minutes_left(NOW, 60)), (Some(OutOfTime::Minutes), Some(0)));
        // From 9:00 to 11:00.
        let morning = limits(timed(Day { windows: 0b1111 << 18, minutes: Day::WHOLE }));
        assert_eq!((morning.out_of_time(NOW, 500), morning.minutes_left(NOW, 500)), (None, Some(50)));
        assert_eq!(morning.out_of_time(Clock { minute: 660, ..NOW }, 0), Some(OutOfTime::Window));
        assert_eq!(morning.out_of_time(Clock { minute: 539, ..NOW }, 0), Some(OutOfTime::Window));
        // Both: what ends first counts.
        let both = limits(timed(Day { windows: 0b1111 << 18, minutes: 30 }));
        assert_eq!((both.minutes_left(NOW, 0), both.minutes_left(NOW, 29)), (Some(30), Some(1)));
        assert_eq!(limits(timed(Day { minutes: 0, ..Day::FREE })).out_of_time(NOW, 0), Some(OutOfTime::Minutes));
        assert_eq!(limits(timed(Day::FREE)).minutes_left(NOW, 1_440), None);
    }

    #[test]
    fn each_day_has_its_own_time() {
        let mut days = [Day::FREE; 7];
        days[1] = Day { windows: 0, minutes: Day::WHOLE };
        let p = limits(Settings { days: Some(days), ..Default::default() });
        for day in 0..7 {
            assert_eq!(p.out_of_time(Clock { day, ..NOW }, 0).is_some(), day == 1);
        }
        // On Sunday it is over at midnight.
        assert_eq!(p.minutes_left(NOW, 0), Some(1_440 - 610));
    }

    #[test]
    fn time_that_was_granted_counts_instead() {
        let mut settings = timed(Day { minutes: 60, ..Day::FREE });
        settings.day_until = Some((Day { minutes: 90, ..Day::FREE }, NOW.now + 60));
        let mut p = limits(settings);
        assert_eq!(p.out_of_time(NOW, 60), None);
        assert_eq!(p.out_of_time(Clock { now: NOW.now + 60, ..NOW }, 60), Some(OutOfTime::Minutes));
        p.unlocked = true;
        assert_eq!(p.out_of_time(NOW, 1_000), None);
    }

    #[test]
    fn addresses_belong_to_the_parts_that_steam_gives_them() {
        use Feature::*;
        let mine = |rest: &str| format!("https://steamcommunity.com/profiles/{ME}{rest}");
        for (url, feature) in [
            ("https://store.steampowered.com/".into(), Some(Store)),
            ("https://store.steampowered.com/app/620/Portal_2/".into(), Some(Store)),
            ("https://checkout.steampowered.com/checkout/".into(), Some(Store)),
            ("https://store.steampowered.com/news/".into(), Some(News)),
            ("https://store.steampowered.com/news/app/620".into(), Some(News)),
            ("https://store.steampowered.com/newsletter".into(), Some(Store)),
            ("https://store.steampowered.com/account/".into(), Some(Profile)),
            ("https://store.steampowered.com/account/redeemwalletcode".into(), Some(Store)),
            ("https://store.steampowered.com/account/familymanagement?tab=requests".into(), None),
            ("https://store.steampowered.com/subscriber_agreement/".into(), None),
            ("https://store.steampowered.com/parental/set".into(), Some(Setup)),
            ("https://store.steampowered.com/parental/blocked".into(), None),
            ("https://help.steampowered.com/fr/".into(), None),
            ("https://steamcommunity.com/".into(), Some(Community)),
            ("https://SteamCommunity.com/app/620/".into(), Some(Community)),
            ("https://steamcommunity.com/market/listings/753/x".into(), Some(Community)),
            ("https://steamcommunity.com/profiles/76561198000000002/".into(), Some(Friends)),
            ("https://steamcommunity.com/profiles/76561198000000002".into(), Some(Friends)),
            ("https://steamcommunity.com/id/somebody".into(), Some(Friends)),
            ("https://steamcommunity.com/profiles/76561198000000002/stats/620/".into(), Some(Community)),
            ("https://steamcommunity.com/tradeoffer/new?partner=1".into(), Some(Trading)),
            ("https://steamcommunity.com/chat".into(), Some(Friends)),
            (mine(""), Some(Profile)),
            (mine("/"), Some(Profile)),
            (mine("/inventory/#pending_gifts"), Some(Profile)),
            (mine("/friends/"), Some(Friends)),
            (mine("/home/"), Some(Friends)),
            (mine("/tradeoffers"), Some(Trading)),
            (mine("0/"), Some(Friends)),
            ("https://steamcommunity.com/my/friends/".into(), Some(Friends)),
            ("https://store.steampowered.com.evil.example/".into(), Some(Browser)),
            ("https://example.com/?https://help.steampowered.com/".into(), Some(Browser)),
            ("https://help.steampowered.com:x@example.com/".into(), Some(Browser)),
            ("https://help.steampowered.com@example.com/".into(), Some(Browser)),
            ("https://help.steampowered.com:8443/".into(), Some(Browser)),
            ("https://steamcommunity.com/linkfilter/?url=https://store.steampowered.com/".into(), None),
            ("https://steamcommunity.com/linkfilter/?u=https%3A%2F%2Fexample.com%2F".into(), Some(Browser)),
            ("https://example.com".into(), Some(Browser)),
            ("file:///etc/passwd".into(), Some(Browser)),
        ] {
            assert_eq!(feature_of_url(&url, ME), feature, "{url}");
        }
    }
}
