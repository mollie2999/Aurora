//! Made-up accounts and a made-up Steam: no real family is asked for anything.

use super::*;
use crate::LaunchArgs;
use proto::Message;

const ME: SteamId = 76561197960265728 + 800_000;
const NOW: Clock = Clock { now: 1_798_366_200, day: 0, minute: 610 };

/// What Steam sends for an account with everything closed and two games decided about.
fn message() -> ParentalSettings {
    let app = |id, allowed| ParentalApp { appid: Some(id), is_allowed: Some(allowed) };
    ParentalSettings {
        steamid: Some(ME),
        is_enabled: Some(true),
        applist_base_id: Some(1),
        applist_base: vec![app(620, true), app(440, true)],
        applist_custom: vec![app(440, false)],
        ..Default::default()
    }
}

fn with_pin(mut s: ParentalSettings, pin: &str) -> ParentalSettings {
    s.passwordhashtype = Some(4);
    s.salt = Some(vec![9; 8]);
    s.passwordhash = Some(pbkdf2(pin.as_bytes(), &[9; 8], 10_000, 32));
    s
}

fn guard(s: &ParentalSettings) -> Guard {
    let mut guard = Guard { me: ME, ..Default::default() };
    guard.set(&s.encode_to_vec());
    guard
}

fn pin(text: &str) -> Secret {
    Secret(text.into())
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[test]
fn hashes_are_those_of_the_standards() {
    // RFC 7914, 11 and 12.
    assert_eq!(hex(&pbkdf2(b"passwd", b"salt", 1, 64)), "55ac046e56e3089fec1691c22544b605f94185216dde0465e68b9d57c20dacbc49ca9cccf179b645991664b39d77ef317c71b845b1e30bd509112041d3a19783");
    assert_eq!(hex(&scrypt(b"pleaseletmein", b"SodiumChloride", 16_384)), "7023bdcb3afd7348461c06cd81fd38ebfda8fbba904f8e3ea9b543f6545da1f2");
    // As Python makes them with Steam's numbers.
    let salt = [1, 2, 3, 4, 5, 6, 7, 8];
    let known = |kind, hash: Vec<u8>| Hash { kind, salt: salt.to_vec(), hash };
    let four = pbkdf2(b"1234", &salt, 10_000, 32);
    assert_eq!(hex(&four), "18d3e2eeb1166a8363b4b08b602af7f6ed61c9ae5967bbb88c0e9ebd114f63cd");
    let six = scrypt(b"1234", &salt, 8_192);
    assert_eq!(hex(&six), "750bb74c6b17136ebea48261a7c1535dc969626781aeb3e8c59b26dc0ccdbe42");
    assert_eq!((known(4, four.clone()).fits(b"1234"), known(4, four.clone()).fits(b"1235")), (Some(true), Some(false)));
    assert_eq!((known(6, six.clone()).fits(b"1234"), known(6, six).fits(b"")), (Some(true), Some(false)));
    assert_eq!(known(5, four).fits(b"1234"), None);
}

#[test]
fn steams_message_is_read() {
    let day = |windows, minutes| ParentalPlaytimeDay { allowed_time_windows: Some(windows), allowed_daily_minutes: Some(minutes) };
    let mut s = message();
    s.enabled_features = Some(0b110);
    s.temporary_enabled_features = Some(0b1000);
    s.rtime_temporary_feature_expiration = Some(99);
    s.utility_appids = vec![431960];
    s.excluded_store_content_descriptors = vec![3];
    s.excluded_community_content_descriptors = vec![5];
    s.playtime_restrictions = Some(ParentalPlaytimeRestrictions { apply_playtime_restrictions: Some(true), playtime_days: vec![day(1, 60), day(3, 1_440)] });
    s.temporary_playtime_restrictions = Some(ParentalTemporaryPlaytimeRestrictions { restrictions: Some(day(7, 90)), rtime_expires: Some(77) });
    let got = settings(&s);
    assert_eq!((got.features, got.more_features), (0b110, (0b1000, 99)));
    // What was decided for this account goes before the list that it comes from.
    assert_eq!(got.apps, Some([(620, true), (440, false)].into()));
    assert!(got.utilities.contains(&431960) && !got.pin && !got.site_license);
    assert_eq!((&got.no_store[..], &got.no_community[..]), (&[3][..], &[5][..]));
    let days = got.days.unwrap();
    assert_eq!(days[..2], [Day { windows: 1, minutes: 60 }, Day { windows: 3, minutes: 1_440 }]);
    assert!(days[2..].iter().all(|d| *d == Day { windows: 0, minutes: 0 }), "days that Steam left out");
    assert_eq!(got.day_until, Some((Day { windows: 7, minutes: 90 }, 77)));

    // Without a list all games are allowed, and times that don't apply don't count.
    s.applist_base_id = Some(0);
    s.playtime_restrictions = Some(ParentalPlaytimeRestrictions { apply_playtime_restrictions: Some(false), playtime_days: vec![day(0, 0)] });
    s.temporary_playtime_restrictions = None;
    let got = settings(&s);
    assert_eq!((got.apps, got.days, got.day_until), (None, None, None));
    assert!(settings(&with_pin(message(), "1234")).pin);
}

#[test]
fn what_cannot_be_read_closes_everything() {
    let mut g = Guard::default();
    g.set(&[0x0a]);
    assert!(g.now().unreadable && g.now().blocks_app(620));
    assert_eq!(g.unlock(&pin("1234")), Err(BadPin::Wrong));
    // The next answer of Steam counts.
    g.set(&message().encode_to_vec());
    assert!(!g.now().unreadable && !g.now().blocks_app(620));
    // Turned off, or none at all.
    g.set(&ParentalSettings { is_enabled: Some(false), ..message() }.encode_to_vec());
    assert!(!g.now().enabled());
    g.set(&message().encode_to_vec());
    g.set(&[]);
    assert!(!g.now().enabled());
}

#[test]
fn a_sign_in_without_the_limits_asks_for_them() {
    let known = message().encode_to_vec();
    // Nothing is known of any.
    let mut g = Guard::default();
    assert!(!g.signed_in(None, 0, 0) && !g.now().enabled());
    assert!(!g.signed_in(Some(&[]), 0, 0) && !g.now().enabled());
    // It had some once.
    let gone = ParentalSettings { is_enabled: Some(false), ..message() }.encode_to_vec();
    assert!(!g.now().ever && !g.signed_in(Some(&gone), 0, 0) && g.now().ever && !g.now().enabled());
    g.set(&[]);
    // The account is marked: closed until Steam has told.
    assert!(g.signed_in(None, FLAG, 0) && g.now().unreadable);
    // Steam sends them.
    assert!(!g.signed_in(Some(&known), FLAG, 0) && !g.now().unreadable && g.now().enabled());
    // Not this time: those from before stay, and Steam is asked.
    assert!(g.signed_in(None, 0, 0) && !g.now().unreadable && g.now().blocks_app(440));
    // They came damaged.
    assert!(g.signed_in(Some(&[0x0a]), FLAG, 0) && g.now().unreadable);
}

#[test]
fn limits_are_kept_for_a_start_without_a_connection() {
    let me = ME + 1;
    Guard::open(me, false).set(&with_pin(message(), "0000").encode_to_vec());
    let mut again = Guard::open(me, true);
    assert_eq!(again.now().reason(), Some(Reason::Pin));
    assert_eq!(again.unlock(&pin("0000")), Ok(true));
    assert!(!again.now().locked());
    // The PIN was for that run.
    assert!(Guard::open(me, true).now().locked());
    // The file goes, but the account is known to have limits.
    std::fs::remove_file(offline::dir(me).join("parental.json")).unwrap();
    assert!(Guard::open(me, true).now().unreadable);
    assert!(!Guard::open(me, false).now().enabled());
    std::fs::write(offline::dir(me).join("parental.json"), "{").unwrap();
    assert!(Guard::open(me, true).now().unreadable);
}

#[test]
fn five_wrong_pins_are_the_last() {
    let mut g = guard(&with_pin(message(), "1234"));
    for _ in 0..4 {
        assert_eq!(g.unlock(&pin("4321")), Err(BadPin::Wrong));
    }
    assert_eq!(g.unlock(&pin("1234")), Ok(true));
    g.lock();
    for _ in 0..4 {
        assert_eq!(g.unlock(&pin("4321")), Err(BadPin::Wrong));
    }
    assert_eq!(g.unlock(&pin("")), Err(BadPin::TooMany));
    assert_eq!(g.unlock(&pin("1234")), Err(BadPin::TooMany));
    assert!(g.now().locked());
    // A child of a family has no PIN, whatever is typed.
    let mut child = guard(&message());
    assert_eq!(child.unlock(&pin("")), Err(BadPin::Wrong));
    // A kind of hash that isn't known here is for Steam to look at.
    let mut other = guard(&ParentalSettings { passwordhashtype: Some(1), ..with_pin(message(), "1234") });
    assert_eq!(other.unlock(&pin("1234")), Ok(false));
    assert!(other.now().locked());
}

#[test]
fn new_limits_apply_at_once_and_the_same_ones_change_nothing() {
    let first = with_pin(message(), "1234");
    let mut g = guard(&first);
    g.unlock(&pin("1234")).unwrap();
    g.set(&first.encode_to_vec());
    assert!(!g.now().locked(), "a lost connection");
    g.set(&ParentalSettings { enabled_features: Some(2), ..first }.encode_to_vec());
    assert!(g.now().locked());
    // The PIN is not in what gets logged.
    assert_eq!(format!("{:?}", Command::UnlockParental(pin("1234"))), "UnlockParental([REDACTED])");
}

#[test]
fn minutes_add_up_for_one_day() {
    let hour = ParentalPlaytimeDay { allowed_time_windows: Some((1 << 48) - 1), allowed_daily_minutes: Some(60) };
    let limited = ParentalSettings { playtime_restrictions: Some(ParentalPlaytimeRestrictions { apply_playtime_restrictions: Some(true), playtime_days: vec![hour; 7] }), ..message() };
    let mut g = guard(&limited);
    let at = |minute: u32| Clock { now: NOW.now + u64::from(minute) * 60, minute: NOW.minute + minute, ..NOW };
    // The first look asks what other computers have used.
    assert_eq!(g.tick(at(0), false), Tick { report: Some((0, 0)), ..Default::default() });
    g.told_minutes(0, 57);
    // A minute counts once the game has run for one.
    assert_eq!(g.tick(at(1), true), Tick { left: Some(3), ..Default::default() });
    assert_eq!(g.tick(at(2), true), Tick { report: Some((0, 1)), left: Some(2), ..Default::default() });
    // It did not get to Steam, so it goes along with the next one.
    g.sent();
    g.not_sent((0, 1));
    assert_eq!(g.tick(at(3), true), Tick { report: Some((0, 2)), left: Some(1), ..Default::default() });
    g.sent();
    assert!(g.refuses_game(620, at(3)).is_none());
    let last = g.tick(at(4), true);
    assert_eq!((last.over, last.left), (Some(OutOfTime::Minutes), Some(0)));
    assert_eq!(g.refuses_game(620, at(4)), Some(Blocked::Time(620, OutOfTime::Minutes)));
    // The next day begins with nothing, and so does the same day a week later.
    let tomorrow = Clock { now: NOW.now + 86_400, day: 1, ..NOW };
    assert!(g.refuses_game(620, tomorrow).is_none());
    let next = g.tick(tomorrow, true);
    assert_eq!((next.report, next.left), (Some((1, 1)), Some(59)), "the game ran past midnight");
    assert!(g.refuses_game(620, Clock { now: tomorrow.now + 7 * 86_400, ..tomorrow }).is_none());
    // What Steam says about another day is no news about this one.
    g.told_minutes(0, 60);
    assert!(g.refuses_game(620, tomorrow).is_none());
    // Without a limit no minute is counted.
    let mut free = guard(&message());
    free.tick(at(0), true);
    assert_eq!(free.tick(at(1), true), Tick::default());
}

#[test]
fn the_time_is_steams_and_does_not_go_back() {
    // 27 December 2026, 10:10:30 on a Sunday.
    let (now, day) = (1_798_366_230, (0, 610));
    assert_eq!(later(now, day, 0), Clock { now: 1_798_366_230, day: 0, minute: 610 });
    assert_eq!(later(now, day, 29), Clock { now: 1_798_366_259, day: 0, minute: 610 });
    assert_eq!(later(now, day, 30).minute, 611);
    assert_eq!((later(now, day, -31).minute, later(now, day, 86_400).day), (609, 1));
    let before = later(now, day, -86_400);
    assert_eq!((before.day, before.minute), (6, 610), "Saturday");
    // The clock of this computer was set back by a day.
    let mut g = guard(&message());
    let real = clock(0);
    g.signed_in(Some(&message().encode_to_vec()), 0, real.now as u32 + 86_400);
    assert_eq!(g.clock().day, (real.day + 1) % 7);
    // The same without a connection: it stays where it was.
    let mut g = guard(&message());
    g.tick(clock(3 * 86_400), false);
    assert!(g.clock().now >= real.now + 3 * 86_400);
    assert_eq!(g.clock().day, (real.day + 3) % 7);
    // Steam knows better.
    g.signed_in(Some(&message().encode_to_vec()), 0, real.now as u32);
    assert_eq!(g.clock().day, real.day);
}

#[test]
fn after_a_sign_in_the_clock_of_the_computer_does_not_count() {
    // Steam said 100000 when the computer had run for 50 seconds. A minute later:
    for (set_to, late) in [(100_060, 0), (100_060 + 86_400, -86_400), (100_060 - 36_000, 36_000)] {
        assert_eq!(behind((100_000, 50), 110, set_to), late);
    }
    let up = uptime();
    // Linux counts from the start of the computer, the others from the first question.
    assert!(up > 0 || cfg!(not(target_os = "linux")));
    assert!(uptime() - up <= 1);
}

#[test]
fn what_was_granted_ends_by_itself() {
    let mut g = guard(&ParentalSettings { temporary_enabled_features: Some(2), rtime_temporary_feature_expiration: Some(NOW.now as u32 + 60), ..message() });
    assert_eq!(g.now().blocks(Feature::Store, NOW.now), None);
    assert!(!g.tick(NOW, false).changed);
    assert!(g.tick(Clock { now: NOW.now + 60, ..NOW }, false).changed);
    assert_eq!(g.now().blocks(Feature::Store, NOW.now), Some(Reason::Ask));
    assert!(!g.tick(Clock { now: NOW.now + 120, ..NOW }, false).changed, "only once");
}

#[test]
fn the_pin_opens_steams_website_with_a_cookie() {
    use reqwest::cookie::CookieStore;
    let cookies = |parental: &str| {
        let jar = crate::market::build_cookie_jar("login", "session", parental);
        ["https://store.steampowered.com/", "https://steamcommunity.com/"].map(|url| String::from_utf8(jar.cookies(&url.parse().unwrap()).unwrap().as_bytes().to_vec()).unwrap())
    };
    assert!(cookies("").iter().all(|c| !c.contains("steamparental")));
    assert!(cookies("5%7C%7Copened").iter().all(|c| c.contains("steamparental=5%7C%7Copened")));
}

#[test]
fn what_a_family_keeps_out_of_the_community_does_not_arrive() {
    use crate::hub::{FileEntry, FilePage, Item, Response};
    use crate::web_pages::{Home, Page, Shared};
    let entry = |id, kinds: &[u32]| FileEntry { id, kinds: kinds.to_vec(), ..Default::default() };
    let kinds = [3, 5];
    let mut files = Event::Hub(Response::Files { key: String::new(), result: Ok(FilePage { total: 3, items: vec![entry(1, &[]), entry(2, &[2, 5]), entry(3, &[1])] }) });
    screen(&[], &mut files);
    assert!(matches!(&files, Event::Hub(Response::Files { result: Ok(page), .. }) if page.items.len() == 3));
    screen(&kinds, &mut files);
    assert!(matches!(&files, Event::Hub(Response::Files { result: Ok(page), .. }) if page.items.iter().map(|e| e.id).eq([1, 3])));
    for (own, fits) in [(vec![], true), (vec![3], false)] {
        let mut item = Event::Hub(Response::Item { file_id: 1, result: Ok(Item { entry: entry(1, &own), required: vec![entry(2, &[5]), entry(3, &[])], ..Default::default() }) });
        screen(&kinds, &mut item);
        let Event::Hub(Response::Item { result, .. }) = item else { panic!() };
        assert_eq!(result.map(|i| i.required.len()).ok(), fits.then_some(1));
    }
    let shared = |kinds: &[u32]| Shared { entry: entry(1, kinds), ..Default::default() };
    let home = Home { week: vec![shared(&[5]), shared(&[])], newest: vec![shared(&[3])], ..Default::default() };
    let mut page = Event::WebPage(crate::web_pages::Response { key: String::new(), result: Ok(Page::WorkshopHome(Box::new(home))) });
    screen(&kinds, &mut page);
    assert!(matches!(&page, Event::WebPage(crate::web_pages::Response { result: Ok(Page::WorkshopHome(home)), .. }) if home.week.len() == 1 && home.newest.is_empty()));
}

/// One command for each way into a part of Steam.
fn into(part: Feature) -> Vec<Command> {
    use crate::hub::Request as Hub;
    let them = ME + 5;
    let page = |url: &str| Command::OpenWebPage(crate::web_window::WebPage { url: url.into(), language: "english", code: "en", words: String::new() });
    match part {
        Feature::Store => vec![
            Command::LoadCart, Command::WishlistAdd { app_id: 620 }, Command::LoadStoreRecommendations { language: String::new() }, Command::LoadUserWishlist { steam_id: them },
            page("https://store.steampowered.com/app/620"), page("https://store.steampowered.com/legal/../app/620/"),
        ],
        Feature::Community => vec![
            Command::WorkshopSubscribe { app_id: 620, file_id: 1 }, Command::LoadMyListings, Command::Hub(Hub::Vote { file_id: 1, up: true }), Command::Hub(Hub::News { app_id: 620, count: 1 }),
            page("https://steamcommunity.com/market/"),
        ],
        Feature::Profile => vec![Command::SaveProfilePrivacy(Default::default()), Command::LoadBadges { steam_id: ME, language: String::new(), order: Default::default(), page: 1 }, Command::PostComment { steam_id: ME, text: String::new() }],
        Feature::Friends => vec![
            Command::SendMessage { to: them, text: String::new() }, Command::LoadHistory { friend: them }, Command::SetPersonaState(Default::default()),
            Command::Voice(VoiceOp::CallFriend(them)), Command::LoadBadges { steam_id: them, language: String::new(), order: Default::default(), page: 1 }, Command::Hub(Hub::LeaveGroup { group: 1 }),
        ],
        Feature::News => vec![page("https://store.steampowered.com/news/app/620")],
        Feature::Trading => vec![Command::LoadTradeOfferUrl, page("https://steamcommunity.com/tradeoffer/1")],
        Feature::Settings => vec![Command::LoadDevices, Command::SignOutDevice { id: 1 }],
        Feature::Browser => vec![page("https://example.com/"), page("https://help.steampowered.com:x@example.com/")],
        Feature::Setup => vec![page("https://store.steampowered.com/parental/set")],
        // Aurora has no console.
        Feature::Console | Feature::Always => Vec::new(),
    }
}

#[test]
fn every_way_into_a_part_is_closed_with_it() {
    for open in Feature::ALL {
        let g = guard(&ParentalSettings { enabled_features: Some(open.bit()), ..message() });
        for part in Feature::ALL {
            for cmd in into(part) {
                let refused = g.refuses(&cmd, NOW).map(|r| r.0);
                assert_eq!(refused, (part != open).then_some(Blocked::Part(part)), "{cmd:?} with only {open:?} open");
            }
        }
        // What has nothing to do with any of them.
        for cmd in [Command::LogOut, Command::StopGame { app_id: 440 }, Command::LoadNotifications, Command::LoadSupportTickets, Command::Voice(VoiceOp::Leave), Command::LoadFamily { language: String::new() }] {
            assert_eq!(g.refuses(&cmd, NOW), None, "{cmd:?}");
        }
    }
    let mut opened = guard(&with_pin(message(), "1234"));
    opened.unlock(&pin("1234")).unwrap();
    assert!(Feature::ALL.into_iter().flat_map(into).all(|cmd| opened.refuses(&cmd, NOW).is_none()));
}

/// A page whose address is open must get what it asks for: it asks only once, and nobody
/// is told that it was refused.
#[test]
fn a_page_gets_what_it_shows_when_its_own_part_is_open() {
    use crate::hub::Request as Hub;
    let (them, language) = (ME + 5, String::new);
    let profile = |rest: &str| format!("https://steamcommunity.com/profiles/{them}{rest}");
    let mine = |rest: &str| format!("https://steamcommunity.com/profiles/{ME}{rest}");
    for (url, asks) in [
        ("https://store.steampowered.com/wishlist/".into(), vec![Command::LoadWishlist, Command::LoadUserWishlist { steam_id: ME }]),
        (format!("https://store.steampowered.com/wishlist/profiles/{them}/"), vec![Command::LoadUserWishlist { steam_id: them }]),
        ("https://store.steampowered.com/points/shop/".into(), vec![Command::LoadPointsBalance, Command::LoadRewardApps, Command::LoadOwnedItems { apps: vec![620] }]),
        ("https://steamcommunity.com/app/620/allnews/".into(), vec![Command::Hub(Hub::News { app_id: 620, count: 20 })]),
        ("https://steamcommunity.com/stats/620/achievements/".into(), [ME, them].map(|steam_id| Command::Hub(Hub::Achievements { steam_id, app_id: 620, language: language() })).into()),
        (profile("/"), vec![Command::LoadProfilePage { steam_id: them, language: language() }, Command::LoadShowcases { steam_id: them, language: language() }]),
        (mine("/"), vec![Command::LoadProfilePage { steam_id: ME, language: language() }, Command::LoadGroups { steam_id: ME }]),
        (profile("/games/"), vec![Command::LoadPlayerGames { steam_id: them, language: language() }]),
        (mine("/games/"), vec![Command::LoadPlayerGames { steam_id: ME, language: language() }]),
        (profile("/recommended/"), vec![Command::LoadReviews { steam_id: them, page: 1 }]),
        (mine("/recommended/"), vec![Command::LoadReviews { steam_id: ME, page: 1 }]),
        (profile("/inventory/"), vec![Command::LoadInventoryApps { steam_id: them }]),
        (mine("/inventory/"), vec![Command::LoadInventoryApps { steam_id: ME }]),
        ("https://steamcommunity.com/market/".into(), vec![Command::LoadMyListings]),
    ] {
        let part = feature_of_url(&url, ME).unwrap();
        let open = guard(&ParentalSettings { enabled_features: Some(part.bit()), ..message() });
        let closed = guard(&message());
        for cmd in asks {
            assert_eq!(open.refuses(&cmd, NOW), None, "{url}: {cmd:?} with {part:?} open");
            assert!(closed.refuses(&cmd, NOW).is_none_or(|(_, tell)| !tell), "{cmd:?}");
        }
    }
}

#[test]
fn what_a_page_has_asked_for_comes_after_the_pin() {
    let mut g = guard(&with_pin(message(), "1234"));
    for cmd in [Command::LoadDevices, Command::LoadAccountSecurity, Command::LoadDevices, Command::SignOutDevice { id: 1 }, Command::Launch { app_id: 440, install_dir: "/none".into(), args: LaunchArgs::default() }] {
        assert!(g.refuses(&cmd, NOW).is_some());
        g.put_off(cmd);
    }
    use crate::screenshots::Request;
    for list in [Request::Space, Request::List { game: None, page: 1 }] {
        g.put_off(Command::Screenshots(list));
    }
    let again: Vec<_> = g.again().iter().map(|c| format!("{c:?}")).collect();
    // Each once, and nothing that somebody has clicked.
    assert_eq!(again, ["LoadDevices", "LoadAccountSecurity", "Screenshots", "Screenshots"]);
    assert!(g.again().is_empty());
}

#[test]
fn a_family_can_be_looked_at_but_not_changed() {
    let (family_id, language) = (1, String::new);
    for (cmd, open) in [
        (Command::LoadFamily { language: language() }, true),
        (Command::JoinFamily { family_id, language: language() }, true),
        (Command::CancelFamilyInvite { family_id, steam_id: ME, language: language() }, true),
        (Command::CancelFamilyInvite { family_id, steam_id: ME + 1, language: language() }, false),
        (Command::CreateFamily { name: "x".into(), language: language() }, false),
        (Command::RenameFamily { family_id, name: "x".into(), language: language() }, false),
        (Command::InviteToFamily { family_id, steam_id: 5, role: model::FamilyRole::Adult, language: language() }, false),
        (Command::RemoveFromFamily { family_id, steam_id: ME, language: language() }, false),
        (Command::DeleteFamily { family_id, language: language() }, false),
    ] {
        // Even with every part open, as an adult can have it with a list of games.
        let g = guard(&ParentalSettings { enabled_features: Some(u32::MAX), ..with_pin(message(), "1234") });
        assert_eq!(g.refuses(&cmd, NOW), (!open).then_some((Blocked::Part(Feature::Always), true)), "{cmd:?}");
    }
}

/// All ways to start a game.
fn starts(app_id: AppId) -> Vec<Command> {
    let (install_dir, args) = (std::path::PathBuf::from("/none"), LaunchArgs::default());
    vec![
        Command::Launch { app_id, install_dir: install_dir.clone(), args: args.clone() },
        Command::LaunchWithoutCloud { app_id, install_dir: install_dir.clone(), args: args.clone() },
        Command::CloudSync { app_id, install_dir: install_dir.clone(), mode: crate::cloud::Mode::Download, keep: None, then_launch: Some(args) },
        Command::AttachGame { app_id, install_dir },
        Command::JoinRunningGame { app_id, friend: 1, connect: String::new() },
    ]
}

#[test]
fn a_closed_game_starts_in_no_way() {
    let g = guard(&message());
    for cmd in starts(440).into_iter().chain([Command::RequestFreeLicense { app_id: 440 }]) {
        assert_eq!(g.refuses(&cmd, NOW), Some((Blocked::App(440), true)), "{cmd:?}");
    }
    assert!(starts(620).iter().all(|cmd| g.refuses(cmd, NOW).is_none()));
    let look = Command::CloudSync { app_id: 440, install_dir: "/none".into(), mode: crate::cloud::Mode::Check, keep: None, then_launch: None };
    assert_eq!(g.refuses(&look, NOW), None, "its saves are still looked after");

    let never = ParentalPlaytimeRestrictions { apply_playtime_restrictions: Some(true), playtime_days: Vec::new() };
    let late = guard(&ParentalSettings { playtime_restrictions: Some(never), utility_appids: vec![431960], ..message() });
    assert!(starts(620).iter().all(|cmd| matches!(late.refuses(cmd, NOW), Some((Blocked::Time(620, _), true)))));
    assert!(starts(431960).iter().all(|cmd| late.refuses(cmd, NOW).is_none()), "a program that takes no time");
}

#[test]
fn extras_and_tools_go_with_what_they_belong_to() {
    let limits = guard(&message()).now().clone();
    let app = |app_id, kind: &str, parent| model::OwnedApp { app_id, kind: kind.into(), parent, ..Default::default() };
    assert!(!hides(&limits, &app(620, "game", None)));
    assert!(hides(&limits, &app(440, "game", None)));
    assert!(hides(&limits, &app(5, "game", None)));
    assert!(!hides(&limits, &app(6202, "DLC", Some(620))) && hides(&limits, &app(6203, "dlc", Some(440))));
    assert!(!hides(&limits, &app(1493710, "tool", None)));
}

#[test]
fn requests_of_a_family_are_read() {
    let purchase = |id, time, action, bought: &[u32]| PurchaseRequest {
        request_id: Some(id), requester_steamid: Some(ME), time_requested: Some(time), requested_packageids: vec![7], requested_bundleids: vec![8],
        response_action: Some(action), responder_steamid: (action != 0).then_some(1), purchased_packageids: bought.to_vec(), ..Default::default()
    };
    let purchases = CFamilyGroupsGetPurchaseRequestsResponse { requests: vec![purchase(1, 10, 0, &[]), purchase(2, 40, 1, &[]), purchase(3, 20, 2, &[7]), purchase(4, 5, 4, &[])] };
    let others = CParentalGetRequestsResponse {
        feature_requests: vec![ParentalFeatureRequest { requestid: Some(5), steamid: Some(ME), features: Some(2), time_requested: Some(30), ..Default::default() }],
        playtime_requests: vec![ParentalPlaytimeRequest { requestid: Some(6), steamid: Some(ME), time_requested: Some(50), approved: Some(true), steamid_responder: Some(1), time_responded: Some(60), ..Default::default() }],
    };
    let list = requests(purchases, others);
    let got: Vec<_> = list.iter().map(|r| (r.id, r.answer.as_ref().map(|a| a.approved))).collect();
    assert_eq!(got, [(6, Some(Some(true))), (2, Some(Some(false))), (5, None), (3, Some(Some(true))), (1, None), (4, Some(None))]);
    assert_eq!(list[4].what, Wanted::Purchase { articles: vec![Article::Package(7), Article::Bundle(8)], names: vec![] });
    assert_eq!(list[2].what, Wanted::Features(2));
}

#[cfg(target_os = "linux")]
mod session {
    use super::*;
    use crate::{Sink, store};
    use model::{LaunchOption, OwnedApp};
    use net::{Packet, emsg};
    use proto::{CAuthenticationAccessTokenGenerateForAppResponse, CMsgClientLicenseList, CMsgProtoBufHeader, c_msg_client_license_list};
    use std::path::PathBuf;
    use std::sync::Mutex;
    use std::time::Duration;
    use tokio::sync::mpsc;

    /// The made-up Steam.
    #[derive(Default)]
    struct Steam {
        calls: Vec<String>,
        settings: Vec<u8>,
        pin: &'static str,
        /// The minutes of today on all computers.
        minutes: u32,
        /// It answers nothing.
        silent: bool,
        /// The `sessionid` that the PIN was given for.
        session: String,
    }

    impl Steam {
        fn answer(&mut self, method: &str, body: &[u8]) -> (i32, Vec<u8>) {
            if self.silent {
                return (2, Vec::new());
            }
            let method = method.trim_end_matches("#1");
            let (code, note, body) = match method {
                "Parental.GetSignedParentalSettings" => (1, String::new(), CParentalGetSignedParentalSettingsResponse { serialized_settings: Some(self.settings.clone()), ..Default::default() }.encode_to_vec()),
                "Parental.ValidatePassword" => {
                    let ask = CParentalValidatePasswordRequest::decode(body).unwrap();
                    self.session = ask.session().into();
                    let right = ask.password() == self.pin && !ask.session().is_empty();
                    (if right { 1 } else { 5 }, String::new(), CParentalValidatePasswordResponse { token: Some("opened".into()) }.encode_to_vec())
                }
                "Authentication.GenerateAccessTokenForApp" => (1, String::new(), CAuthenticationAccessTokenGenerateForAppResponse { access_token: Some("access".into()), ..Default::default() }.encode_to_vec()),
                "Parental.RequestFeatureAccess" => (1, CParentalRequestFeatureAccessRequest::decode(body).unwrap().features().to_string(), Vec::new()),
                "Parental.RequestPlaytime" => {
                    let ask = CParentalRequestPlaytimeRequest::decode(body).unwrap();
                    let today = ask.current_playtime_restrictions.unwrap_or_default();
                    // Asked twice is still asked.
                    (84, format!("{} until {}", today.allowed_daily_minutes(), ask.time_expires() % 60), Vec::new())
                }
                "Parental.ReportPlaytimeAndNotify" => {
                    let ask = CParentalReportPlaytimeAndNotifyRequest::decode(body).unwrap();
                    self.minutes += ask.minutes_used();
                    (1, ask.minutes_used().to_string(), Vec::new())
                }
                _ => return (2, Vec::new()),
            };
            self.calls.push(format!("{} {note}", method.trim_start_matches("Parental.")).trim_end().into());
            (code, body)
        }
    }

    struct Pc {
        steam: Arc<Mutex<Steam>>,
        commands: mpsc::UnboundedSender<Command>,
        events: mpsc::UnboundedReceiver<Event>,
        /// What Steam sends by itself.
        notes: mpsc::UnboundedSender<Packet>,
        game: PathBuf,
        apps: [AppId; 2],
        me: SteamId,
        session: tokio::task::JoinHandle<()>,
    }

    /// Two games on this computer, and an account with these limits.
    async fn pc(number: u32, limits: impl FnOnce([AppId; 2]) -> ParentalSettings, online: bool, sent: bool) -> Pc {
        let me = ME + 1_000 + u64::from(number);
        let apps = [1_900_000_000 + number * 2, 1_900_000_001 + number * 2];
        let game = store::config_dir().join(format!("parental/{number}"));
        std::fs::create_dir_all(&game).unwrap();
        std::fs::write(game.join("game.sh"), "#!/bin/sh\necho x > ran\nexec sleep 8\n").unwrap();
        std::fs::set_permissions(game.join("game.sh"), std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        let owned = apps.map(|app_id| OwnedApp {
            app_id,
            name: format!("Invented {app_id}"),
            kind: "game".into(),
            launch: vec![LaunchOption { executable: "game.sh".into(), os_list: "linux".into(), ..Default::default() }],
            ..Default::default()
        });
        crate::pics::save_library(me, owned.to_vec());
        offline::save_account(&offline::AccountCache { steam_id: me, apps: owned.to_vec(), limited: !online, ..Default::default() });
        let settings = limits(apps).encode_to_vec();
        if !online {
            Guard::open(me, false).set(&settings);
        }
        let steam = Arc::new(Mutex::new(Steam { settings: settings.clone(), pin: "1234", ..Default::default() }));
        let (commands, inbox) = mpsc::unbounded_channel();
        let (out, events) = mpsc::unbounded_channel();
        let (notes, link) = connect(&steam);
        let (flags, parental) = if sent { (0, Some(settings)) } else { (FLAG, None) };
        let session = tokio::spawn(async move {
            let sink: Sink = Arc::new(move |e| _ = out.send(e));
            let _ = crate::session::signed_in_with(online.then_some(link), inbox, sink, me, flags, parental).await;
        });
        commands.send(Command::CloudSettings { steam_root: Some(store::config_dir().join("steam")), disabled: apps.to_vec() }).unwrap();
        Pc { steam, commands, events, notes, game, apps, me, session }
    }

    fn connect(steam: &Arc<Mutex<Steam>>) -> (mpsc::UnboundedSender<Packet>, (Connection, net::connection::Events)) {
        let (conn, mut sent) = Connection::loopback();
        conn.set_session(1, 1);
        let (notes, events) = mpsc::unbounded_channel();
        let licenses = CMsgClientLicenseList { eresult: Some(1), licenses: vec![c_msg_client_license_list::License { package_id: Some(1), ..Default::default() }] };
        notes.send(Packet::decode(&Packet::encode(emsg::CLIENT_LICENSE_LIST, &CMsgProtoBufHeader::default(), &licenses)).unwrap().unwrap()).unwrap();
        let (server, steam, note) = (conn.clone(), steam.clone(), notes.clone());
        tokio::spawn(async move {
            while let Some(bytes) = sent.recv().await {
                let p = Packet::decode(&bytes).unwrap().unwrap();
                let method = p.header.target_job_name().to_owned();
                if p.header.jobid_source.is_none() || method.is_empty() {
                    continue;
                }
                let (code, body) = steam.lock().unwrap().answer(&method, &p.body);
                let header = CMsgProtoBufHeader { jobid_target: p.header.jobid_source, eresult: Some(code), ..Default::default() };
                server.receive(Packet { header, body, ..p });
                if method.starts_with("Parental.ReportPlaytime") && code == 1 {
                    let minutes = steam.lock().unwrap().minutes;
                    let _ = note.send(notice("NotifyPlaytimeUsed", &CParentalPlaytimeUsedNotification { day_of_week: Some(clock(0).day), minutes_used: Some(minutes) }));
                }
            }
        });
        (notes, (conn, events))
    }

    fn notice(name: &str, body: &impl Message) -> Packet {
        let header = CMsgProtoBufHeader { target_job_name: Some(format!("ParentalClient.{name}#1")), ..Default::default() };
        Packet { emsg: emsg::SERVICE_METHOD, header, body: body.encode_to_vec() }
    }

    impl Pc {
        async fn until<T>(&mut self, what: &str, mut found: impl FnMut(Event) -> Option<T>) -> T {
            let wait = async {
                loop {
                    if let Some(found) = found(self.events.recv().await.expect("the session goes on")) {
                        return found;
                    }
                }
            };
            tokio::time::timeout(Duration::from_secs(20), wait).await.unwrap_or_else(|_| panic!("no {what}"))
        }

        /// The next library that the window gets.
        async fn library(&mut self) -> Vec<AppId> {
            let mut ids: Vec<_> = self.until("library", |e| if let Event::Apps(apps) = e { Some(apps.iter().map(|a| a.app_id).collect::<Vec<_>>()) } else { None }).await;
            ids.sort();
            ids
        }

        async fn blocked(&mut self) -> Blocked {
            self.until("refusal", |e| match e {
                Event::ParentalBlocked(why) => Some(why),
                Event::GameStarted { .. } => panic!("the game has started"),
                _ => None,
            }).await
        }

        fn send(&self, cmd: Command) {
            self.commands.send(cmd).unwrap();
        }

        fn start(&self, app_id: AppId) {
            self.send(Command::Launch { app_id, install_dir: self.game.clone(), args: Default::default() });
        }

        async fn runs(&mut self, app_id: AppId) {
            self.start(app_id);
            self.until("start", |e| match e {
                Event::GameStarted { .. } => Some(()),
                Event::ParentalBlocked(why) => panic!("{why:?}"),
                Event::Error(e) => panic!("{e}"),
                _ => None,
            }).await;
        }
    }

    /// A child: only the first game is allowed.
    fn child(apps: [AppId; 2]) -> ParentalSettings {
        ParentalSettings { applist_base: vec![ParentalApp { appid: Some(apps[0]), is_allowed: Some(true) }], applist_custom: vec![], ..message() }
    }

    fn minutes(apps: [AppId; 2], minutes: u32) -> ParentalSettings {
        let day = ParentalPlaytimeDay { allowed_time_windows: Some((1 << 48) - 1), allowed_daily_minutes: Some(minutes) };
        ParentalSettings { playtime_restrictions: Some(ParentalPlaytimeRestrictions { apply_playtime_restrictions: Some(true), playtime_days: vec![day; 7] }), ..child(apps) }
    }

    #[tokio::test]
    async fn a_child_sees_and_starts_only_what_is_allowed() {
        let mut pc = pc(1, child, true, true).await;
        // The limits come before the account and its library.
        let first = pc.until("limits", |e| match e {
            Event::Parental(p) => Some(p),
            Event::LoggedIn { .. } | Event::Apps(_) => panic!("too late"),
            _ => None,
        }).await;
        assert_eq!(first.reason(), Some(Reason::Ask));
        let [yes, no] = pc.apps;
        assert_eq!(pc.library().await, [yes]);
        for cmd in starts(no) {
            pc.send(cmd);
            assert_eq!(pc.blocked().await, Blocked::App(no));
        }
        pc.send(Command::SendMessage { to: 5, text: "x".into() });
        assert_eq!(pc.blocked().await, Blocked::Part(Feature::Friends));
        pc.runs(yes).await;
        pc.send(Command::StopGame { app_id: yes });
        // What the child can do about it.
        pc.send(Command::AskForFeature(Feature::Store));
        assert_eq!(pc.until("answer", |e| if let Event::FeatureAskedFor { feature, result } = e { Some((feature, result)) } else { None }).await, (Feature::Store, Ok(())));
        pc.send(Command::AskForPlaytime);
        assert_eq!(pc.until("answer", |e| if let Event::PlaytimeAskedFor(result) = e { Some(result) } else { None }).await, Ok(()), "it was asked for before");
        assert!(["RequestFeatureAccess 2", "RequestPlaytime 1440 until 0"].iter().all(|c| pc.steam.lock().unwrap().calls.iter().any(|m| m == c)), "{:?}", pc.steam.lock().unwrap().calls);
    }

    #[tokio::test]
    async fn a_game_closes_when_its_time_is_over() {
        let mut pc = pc(2, |apps| minutes(apps, 60), true, true).await;
        // Another computer has used most of the hour.
        pc.steam.lock().unwrap().minutes = 57;
        pc.library().await;
        // Steam tells of it after the first question.
        while pc.steam.lock().unwrap().calls.is_empty() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let game = pc.apps[0];
        pc.runs(game).await;
        assert_eq!(pc.blocked_after_start().await, Blocked::Time(game, OutOfTime::Minutes));
        pc.until("end", |e| matches!(e, Event::GameStopped { .. }).then_some(())).await;
        // The last minutes are still on their way to Steam when the game stops.
        let steam = pc.steam.clone();
        let told = async {
            while steam.lock().unwrap().minutes < 60 {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        };
        let _ = tokio::time::timeout(Duration::from_secs(10), told).await;
        let (told, calls) = {
            let steam = steam.lock().unwrap();
            (steam.minutes, format!("{:?}", steam.calls))
        };
        // A minute is a tenth of a second here. On a busy computer the game takes longer than
        // that to close, and it plays on meanwhile.
        assert!((60..=65).contains(&told), "{told} {calls}");
        pc.start(game);
        assert_eq!(pc.blocked().await, Blocked::Time(game, OutOfTime::Minutes));
        // Neither does a game that isn't Steam's.
        assert_eq!(crate::spawn_non_steam(&pc.game.join("game.sh").to_string_lossy(), "", "", None, None).err(), Some(sentence(OutOfTime::Minutes).into()));
        // An adult has given more.
        pc.notes.send(notice("NotifySettingsChange", &CParentalParentalSettingsChangeNotification { serialized_settings: Some(minutes(pc.apps, 90).encode_to_vec()), ..Default::default() })).unwrap();
        pc.until("limits", |e| matches!(e, Event::Parental(_)).then_some(())).await;
        pc.runs(game).await;
        pc.send(Command::StopGame { app_id: game });
    }

    #[tokio::test]
    async fn a_game_that_is_not_steams_closes_too() {
        let mut pc = pc(3, |apps| minutes(apps, 2), true, true).await;
        pc.library().await;
        let mut other = crate::spawn_non_steam(&pc.game.join("game.sh").to_string_lossy(), "", "", None, None).unwrap().unwrap();
        assert!(matches!(pc.blocked().await, Blocked::Time(0, OutOfTime::Minutes)));
        let ended = tokio::task::spawn_blocking(move || other.wait());
        tokio::time::timeout(Duration::from_secs(10), ended).await.expect("it was closed").unwrap().unwrap();
    }

    #[tokio::test]
    async fn the_next_account_is_not_held_by_the_limits_of_the_last_one() {
        let mut kid = pc(9, |apps| minutes(apps, 0), true, true).await;
        kid.library().await;
        let program = kid.game.join("game.sh").to_string_lossy().into_owned();
        assert_eq!(crate::spawn_non_steam(&program, "", "", None, None).err(), Some(sentence(OutOfTime::Minutes).into()), "from the start");
        kid.send(Command::LogOut);
        kid.session.await.unwrap();
        let mut adult = pc(10, |_| ParentalSettings { is_enabled: Some(false), ..message() }, true, true).await;
        adult.library().await;
        let mut other = crate::spawn_non_steam(&program, "", "", None, None).unwrap().unwrap();
        crate::launch::kill_tree(other.id());
        let _ = tokio::task::spawn_blocking(move || other.wait()).await;
    }

    #[tokio::test]
    async fn what_goes_on_without_aurora_counts_again_with_the_next_one() {
        let kid = |apps| minutes(apps, 30);
        let mut first = pc(11, kid, true, true).await;
        first.library().await;
        let game = first.apps[0];
        first.runs(game).await;
        // It would outlive its father, as a game does.
        let mut other = crate::spawn_non_steam(&first.game.join("game.sh").to_string_lossy(), "", "", None, None).unwrap().unwrap();
        assert_eq!(offline::limited_open(first.me), [(game, first.game.clone())]);
        drop(first.commands);
        first.session.await.unwrap();
        with_others(|o| *o = Default::default());

        let mut again = pc(11, kid, true, true).await;
        again.library().await;
        assert_eq!(others(), [other.id()]);
        again.notes.send(notice("NotifySettingsChange", &CParentalParentalSettingsChangeNotification { serialized_settings: Some(minutes(again.apps, 0).encode_to_vec()), ..Default::default() })).unwrap();
        assert_eq!(again.blocked_after_start().await, Blocked::Time(game, OutOfTime::Minutes));
        let ended = tokio::task::spawn_blocking(move || other.wait());
        tokio::time::timeout(Duration::from_secs(10), ended).await.expect("the other one was closed").unwrap().unwrap();
        let closed = async {
            while !offline::limited_open(again.me).is_empty() {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        };
        tokio::time::timeout(Duration::from_secs(20), closed).await.expect("the game was closed");
        assert!(others().is_empty());
    }

    #[tokio::test]
    async fn what_was_put_off_is_asked_again_after_the_pin() {
        let mut pc = pc(12, |apps| with_pin(child(apps), "1234"), true, true).await;
        pc.library().await;
        pc.send(Command::LoadDevices);
        pc.send(Command::UnlockParental(pin("1234")));
        pc.until("answer", |e| matches!(e, Event::Devices(_)).then_some(())).await;
    }

    /// What a helper has heard since its last start, and how many have ended.
    fn heard(dir: &std::path::Path, args: u32) -> (String, usize) {
        let log = std::fs::read_to_string(dir.join(args.to_string())).unwrap_or_default();
        (log.rsplit("start\n").next().unwrap_or_default().into(), log.matches("ended\n").count())
    }

    #[tokio::test]
    async fn pages_of_the_website_follow_the_limits() {
        use crate::web_view::{End, View};
        use crate::web_window::{STAND_IN, WebPage, tests::stand_in};
        async fn wait(what: &str, done: impl Fn() -> bool) {
            let wait = async { while !done() { tokio::time::sleep(Duration::from_millis(10)).await } };
            tokio::time::timeout(Duration::from_secs(20), wait).await.unwrap_or_else(|_| panic!("no {what}"));
        }
        let dir = tempfile::tempdir().unwrap();
        let dir = dir.path();
        // One file for the window, which has one argument, and one for the page in the main window with three.
        let says = "echo start >> $#\nwhile read -r line; do echo \"$line\" >> $#; done\necho ended >> $#";
        STAND_IN.set(Some(stand_in(dir, says)));
        let mut pc = pc(13, |apps| with_pin(child(apps), "1234"), true, true).await;
        pc.library().await;
        let page = |url: &str| WebPage { url: url.into(), language: "english", code: "en", words: String::new() };
        let open = |pc: &Pc, url: &str| {
            let view = View::new(|| ()).unwrap();
            pc.send(Command::OpenWebView { door: view.door(), page: page(url) });
            view
        };
        // What is always open. The helper knows the rest.
        let help = open(&pc, "https://help.steampowered.com/");
        wait("help page", || heard(dir, 3).0.contains("LOAD https://help")).await;
        let lines = heard(dir, 3).0;
        assert!(lines.contains(&format!("LIMITS {} {}\n", 0b1000_0111_1111_1110, pc.me)) && !lines.contains("steamparental"), "{lines}");

        pc.send(Command::UnlockParental(pin("1234")));
        pc.until("answer", |e| if let Event::ParentalUnlocked(result) = e { Some(result) } else { None }).await.unwrap();
        // The click goes on at once. The page waits for Steam's answer to the PIN.
        pc.send(Command::OpenWebPage(page("https://store.steampowered.com/")));
        let _store = open(&pc, "https://store.steampowered.com/");
        assert_eq!(help.seen().end, Some(End::Again));
        for args in [1, 3] {
            wait("store", || heard(dir, args).0.contains("LOAD https://store")).await;
            let lines = heard(dir, args).0;
            let session = pc.steam.lock().unwrap().session.clone();
            assert!(lines.contains(&format!("LIMITS 0 {}\n", pc.me)), "{lines}");
            assert!(lines.contains(&format!("COOKIE store.steampowered.com sessionid {session}\n")) && lines.contains("%7C%7Copened\n"), "the cookies belong together: {lines}");
        }
        assert_eq!((heard(dir, 1).1, heard(dir, 3).1), (0, 1), "the window that has just opened stays");

        pc.send(Command::LockParental);
        wait("end of both", || (heard(dir, 1).1, heard(dir, 3).1) == (1, 2)).await;
        let _help = open(&pc, "https://help.steampowered.com/");
        wait("help page", || heard(dir, 3).0.contains("LOAD https://help")).await;
        assert!(!heard(dir, 3).0.contains("steamparental"));
        STAND_IN.set(None);
    }

    #[tokio::test]
    async fn the_pin_opens_and_closes_everything() {
        let mut pc = pc(4, |apps| with_pin(child(apps), "1234"), true, true).await;
        let [yes, no] = pc.apps;
        assert_eq!(pc.library().await, [yes]);
        let answer = |e| if let Event::ParentalUnlocked(result) = e { Some(result) } else { None };
        pc.send(Command::UnlockParental(pin("9999")));
        assert_eq!(pc.until("answer", answer).await, Err(BadPin::Wrong));
        pc.start(no);
        assert_eq!(pc.blocked().await, Blocked::App(no));
        pc.send(Command::UnlockParental(pin("1234")));
        assert_eq!(pc.library().await, [yes, no]);
        assert_eq!(pc.until("answer", answer).await, Ok(()));
        pc.runs(no).await;
        pc.send(Command::StopGame { app_id: no });
        // A wrong PIN is not sent to Steam. The right one opens its website.
        while pc.steam.lock().unwrap().calls.iter().filter(|c| *c == "ValidatePassword").count() == 0 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert_eq!(pc.steam.lock().unwrap().calls.iter().filter(|c| *c == "ValidatePassword").count(), 1);
        pc.send(Command::LockParental);
        assert_eq!(pc.library().await, [yes]);
        // The PIN is in no file.
        for file in std::fs::read_dir(offline::dir(pc.me)).unwrap().flatten() {
            assert!(!std::fs::read_to_string(file.path()).unwrap_or_default().contains("\"1234\""), "{:?}", file.path());
        }
    }

    #[tokio::test]
    async fn steam_looks_at_a_pin_that_aurora_cannot() {
        let mut pc = pc(5, |apps| ParentalSettings { passwordhashtype: Some(1), ..with_pin(child(apps), "1234") }, true, true).await;
        pc.library().await;
        let answer = |e| if let Event::ParentalUnlocked(result) = e { Some(result) } else { None };
        for (typed, result) in [("9999", Err(BadPin::Wrong)), ("1234", Ok(()))] {
            pc.send(Command::UnlockParental(pin(typed)));
            assert_eq!(pc.until("answer", answer).await, result);
        }
    }

    #[tokio::test]
    async fn an_account_with_limits_stays_closed_until_they_are_known() {
        let mut pc = pc(6, child, true, false).await;
        let limits = |e| if let Event::Parental(p) = e { Some(p) } else { None };
        assert_eq!(pc.until("limits", limits).await.reason(), Some(Reason::Unreadable));
        assert!(pc.library().await.is_empty());
        // Steam was asked by itself.
        assert_eq!(pc.until("limits", limits).await.reason(), Some(Reason::Ask));
        assert_eq!(pc.library().await, [pc.apps[0]]);
    }

    #[tokio::test]
    async fn an_account_whose_limits_steam_does_not_tell_stays_closed() {
        let mut pc = pc(7, child, true, false).await;
        pc.steam.lock().unwrap().silent = true;
        let limits = |e| if let Event::Parental(p) = e { Some(p) } else { None };
        for _ in 0..2 {
            assert_eq!(pc.until("limits", limits).await.reason(), Some(Reason::Unreadable));
        }
        for app in pc.apps {
            pc.start(app);
            assert_eq!(pc.blocked().await, Blocked::App(app));
        }
        // "Try again".
        pc.steam.lock().unwrap().silent = false;
        pc.send(Command::ReadParental);
        assert_eq!(pc.until("limits", limits).await.reason(), Some(Reason::Ask));
    }

    #[tokio::test]
    async fn without_a_connection_the_limits_are_those_of_the_last_time() {
        let mut pc = pc(8, |apps| with_pin(child(apps), "1234"), false, false).await;
        let [yes, no] = pc.apps;
        assert_eq!(pc.library().await, [yes]);
        pc.start(no);
        assert_eq!(pc.blocked().await, Blocked::App(no));
        pc.send(Command::UnlockParental(pin("1234")));
        assert_eq!(pc.library().await, [yes, no]);
        assert!(pc.steam.lock().unwrap().calls.is_empty());
    }

    impl Pc {
        async fn blocked_after_start(&mut self) -> Blocked {
            self.until("end of the time", |e| if let Event::ParentalBlocked(why) = e { Some(why) } else { None }).await
        }
    }
}
