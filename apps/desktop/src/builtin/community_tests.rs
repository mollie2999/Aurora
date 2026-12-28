//! The community pages of the Steam interface, drawn and clicked on without a
//! window: hubs, groups, the Workshop, the Market and Steam Support. Groups and
//! what is written are tried in the form of the other themes too.

use super::*;
use client::web_pages::{Found, Front, Good, HubHead, Page, Query, Request, Response};
use client::{Command, Event, workshop::Change};
use egui::{Pos2, Rect, Shape, vec2};
use extensions::{Action, Ctx, Extension};
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};
use ui::Theme;

struct Bench<E: Extension> {
    egui: egui::Context,
    theme: Theme,
    page: E,
    name: &'static str,
    state: client::State,
    local: local::LocalState,
    client: client::Client,
    sent: UnboundedReceiver<Command>,
    time: f64,
    high: f32,
    actions: Vec<Action>,
}

impl<E: Extension> Bench<E> {
    /// `page` at `arg`, on a window so high that all of it is drawn.
    fn new(mut page: E, name: &'static str, arg: Option<&str>) -> Self {
        let theme = Theme { widget_style: ui::WidgetStyle::Steam, ..Theme::nevko() };
        let egui = egui::Context::default();
        ui::install_fonts(&egui);
        theme.apply(&egui);
        let (tx, sent) = unbounded_channel();
        page.on_navigate(name, arg);
        let state = client::State { steam_id: 1, ..Default::default() };
        Self { egui, theme, page, name, state, local: Default::default(), client: client::Client::from_sender(tx), sent, time: 0.0, high: 6000.0, actions: Vec::new() }
    }

    /// The texts of one frame and where they stand.
    fn draw(&mut self, events: Vec<egui::Event>) -> Vec<(String, Rect)> {
        self.time += 0.2;
        let (mut registry, mut actions) = (Registry::default(), Vec::new());
        let ctx = &mut Ctx::new(&self.state, &self.local, &self.theme, 1.0, &self.client, &mut registry, &mut actions);
        let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1252.0, self.high))), events, time: Some(self.time), ..Default::default() };
        let (page, name) = (&mut self.page, self.name);
        let mut out = self.egui.run_ui(input, |ui| {
            page.page(name, ui, ctx);
        });
        out.textures_delta.clear();
        self.actions.extend(actions);
        fn walk(shape: &Shape, out: &mut Vec<(String, Rect)>) {
            match shape {
                Shape::Text(t) => out.push((t.galley.text().to_owned(), t.visual_bounding_rect())),
                Shape::Vec(v) => v.iter().for_each(|s| walk(s, out)),
                _ => {}
            }
        }
        let mut found = vec![];
        out.shapes.iter().for_each(|s| walk(&s.shape, &mut found));
        found
    }

    fn settle(&mut self) -> Vec<(String, Rect)> {
        (0..3).for_each(|_| drop(self.draw(vec![])));
        self.draw(vec![])
    }

    fn has(&mut self, text: &str) -> bool {
        self.settle().iter().any(|t| t.0.contains(text))
    }

    fn press(&mut self, label: &str) {
        let all = self.settle();
        let at = all.iter().rfind(|t| t.0 == label).unwrap_or_else(|| panic!("no {label} in {:?}", all.iter().map(|t| &t.0).collect::<Vec<_>>())).1.center();
        self.click(at);
    }

    fn click(&mut self, at: Pos2) {
        let button = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
        for event in [egui::Event::PointerMoved(at), button(true), button(false)] {
            self.draw(vec![event]);
        }
    }

    fn commands(&mut self) -> Vec<Command> {
        std::iter::from_fn(|| self.sent.try_recv().ok()).collect()
    }

    fn asked(&mut self) -> Vec<Request> {
        self.settle();
        self.commands().into_iter().filter_map(|c| if let Command::WebPage(r) = c { Some(r) } else { None }).collect()
    }

    /// Follow the last navigation as the app does.
    fn follow(&mut self) -> (String, Option<String>) {
        let last = self.actions.drain(..).filter_map(|a| if let Action::Navigate { page, arg } = a { Some((page, arg)) } else { None }).last().expect("a navigation");
        self.page.on_navigate(&last.0, last.1.as_deref());
        last
    }

    fn answer(&mut self, req: &Request, page: Page) {
        self.state.apply(&Event::WebPage(Response { key: req.key(), result: Ok(page) }));
    }
}

fn news(app_id: u32) -> client::feed::Post {
    let html = "<p>Words of the update, with no link in them.</p>";
    client::feed::Post { kind: client::feed::PostKind::Announcement, app_id, title: "Big update".into(), html: html.into(), url: format!("https://steamcommunity.com/ogg/{app_id}/announcements/detail/1"), ..Default::default() }
}

#[test]
fn a_news_opens_from_its_text_and_closes_with_its_tab() {
    let mut b = Bench::new(hub::Hub::default(), "hub", Some("255710/news"));
    b.settle();
    let queries: Vec<_> = b.commands().into_iter().filter_map(|c| if let Command::Hub(client::hub::Request::Explore(q)) = c { Some(q) } else { None }).collect();
    b.state.apply(&Event::Hub(client::hub::Response::Explore { key: queries[0].key(), result: Ok(client::feed::Feed { posts: vec![news(255710)], ..Default::default() }) }));
    b.press("Words of the update, with no link in them.");
    assert!(b.has("Read the comments"), "a click on the text opens it");
    b.press("Reviews");
    assert_eq!(b.follow().1.as_deref(), Some("255710/reviews"));
    assert!(!b.has("Read the comments"));
}

#[test]
fn a_news_on_the_front_of_a_hub_opens() {
    let mut b = Bench::new(hub::Hub::default(), "hub", Some("620010"));
    let asked = b.asked();
    b.answer(&asked[0], Page::HubHead(HubHead { name: "City".into(), posts: vec![news(620010)], ..Default::default() }));
    b.press("Big update");
    assert!(b.has("Read the comments"));
    b.press("News");
    assert!(!b.has("Read the comments"));
}

#[test]
fn a_whole_collection_is_one_question_and_one_command() {
    let mut b = Bench::new(hub::Hub::default(), "workshop_item", Some("99998"));
    let entry = |id: u64| client::hub::FileEntry { id, app_id: 620, title: format!("Item {id}"), size: 1 << 20, ..Default::default() };
    let item = client::hub::Item { entry: entry(99_998), app_name: "Portal 2".into(), file_type: client::hub::COLLECTION, required: (1..=40).map(entry).collect(), ..Default::default() };
    b.state.hub.items.insert(99_998, Ok(item));
    b.settle();
    let marks = b.commands().into_iter().filter_map(|c| if let Command::Hub(client::hub::Request::Marks { file_ids, .. }) = c { Some(file_ids.len()) } else { None }).collect::<Vec<_>>();
    assert_eq!(marks, [40], "asked for once, all together");
    b.state.hub.subscribe(&[3, 4], true);
    let changes = |b: &mut Bench<hub::Hub>| b.commands().into_iter().filter_map(|c| if let Command::WorkshopChange { change, .. } = c { Some(change) } else { None }).collect::<Vec<_>>();
    let whole = |only| Change::Collection { id: 99_998, count: 40, only };
    b.press("Subscribe to all");
    assert!(changes(&mut b).is_empty(), "it asks first");
    assert!(b.has("Items to add: 38. Size: 38 MB."), "without the two that are there");
    b.press("Add Only");
    assert_eq!(changes(&mut b), [whole(false)]);
    b.press("Unsubscribe from all");
    assert!(changes(&mut b).is_empty() && b.has("Unsubscribe from 2 items?") && b.has("Items: 2. Size: 2 MB."), "it asks first");
    b.press("Cancel");
    assert!(changes(&mut b).is_empty() && !b.has("Unsubscribe from 2 items?"));
    b.press("Unsubscribe from all");
    b.press("Unsubscribe");
    assert_eq!(changes(&mut b), [Change::Leave(vec![3, 4])]);
    b.press("Subscribe to all");
    b.press("Overwrite My Subscriptions");
    assert!(changes(&mut b).is_empty(), "it asks twice before others go");
    b.press("Yes, Overwrite My Subscriptions");
    assert_eq!(changes(&mut b), [whole(true)]);
}

#[test]
fn words_in_a_workshop_are_found_by_how_well_they_fit() {
    let mut b = Bench::new(workshop::Workshop::default(), "workshop", Some("294100/browse"));
    b.asked();
    let field = b.settle().iter().find(|t| t.0.starts_with("Search ")).expect("the field").1.center();
    let click = |pressed| egui::Event::PointerButton { pos: field, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
    let enter = |pressed| egui::Event::Key { key: egui::Key::Enter, physical_key: None, pressed, repeat: false, modifiers: Default::default() };
    for event in [egui::Event::PointerMoved(field), click(true), click(false), egui::Event::Text("harmony".into()), enter(true), enter(false)] {
        b.draw(vec![event]);
    }
    let asked = b.asked();
    let Some(Request::WorkshopItems(q)) = asked.last() else { panic!("{asked:?}") };
    assert_eq!((q.search.as_str(), q.sort.as_str(), q.page), ("harmony", "textsearch", 1));
}

#[test]
fn a_card_of_a_workshop_has_its_own_button() {
    let mut b = Bench::new(workshop::Workshop::default(), "workshop", Some("431961/browse"));
    let asked = b.asked();
    let about = client::web_pages::About { name: "Walls".into(), from_lists: true, ..Default::default() };
    let item = |id: u64| client::web_pages::Shared { entry: client::hub::FileEntry { id, app_id: 431961, title: format!("Item {id}"), ..Default::default() }, ..Default::default() };
    b.answer(&asked[0], Page::WorkshopItems(client::web_pages::Items { about, items: vec![item(70_007), item(70_008)], total: 2, pages: 1 }));
    b.state.hub.subscribe(&[70_008], true);
    let mut click = |title: &str| {
        // The button is in the corner at the right bottom of a card 212 wide.
        let title = b.settle().into_iter().find(|t| t.0 == title).expect("the card").1;
        let at = Pos2::new(title.left() + 187.0, title.center().y + 24.0);
        let button = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
        for event in [egui::Event::PointerMoved(at), egui::Event::PointerMoved(at), button(true), button(false)] {
            b.draw(vec![event]);
        }
        let sent = b.commands().into_iter().filter(|c| matches!(c, Command::WorkshopSubscribe { .. } | Command::WorkshopChange { .. })).map(|c| format!("{c:?}")).collect::<Vec<_>>();
        assert!(b.actions.is_empty(), "the card itself stays closed");
        sent
    };
    assert_eq!(click("Item 70007"), ["WorkshopSubscribe { app_id: 431961, file_id: 70007 }"]);
    assert_eq!(click("Item 70008"), ["WorkshopChange { app_id: 431961, change: Leave([70008]) }"]);
}

fn good(i: u32, app_id: u32) -> Good {
    Good { app_id, hash_name: format!("{app_id}-{i}"), name: format!("Thing {i}"), price: "0,09 €".into(), for_sale: 7, ..Default::default() }
}

#[test]
fn a_kind_of_community_things_is_searched_for_with_its_tag() {
    let mut b = Bench::new(crate::steam::market::Market::default(), "market", None);
    // Another test may have asked for the same page a moment ago.
    b.answer(&Request::MarketFront { language: "english".into() }, Page::MarketFront(Front { community: (0..12).map(|i| good(i, 753)).collect(), shelves: vec![vec![good(1, 730)]], ..Default::default() }));
    b.press("Trading cards and booster packs");
    b.commands();
    b.follow();
    let asked = b.asked();
    let Some(Request::MarketSearch(q)) = asked.first() else { panic!("{asked:?}") };
    assert_eq!((q.app_id, q.tags.values().flatten().map(String::as_str).collect::<Vec<_>>()), (753, vec!["item_class_2"]));
}

#[test]
fn a_long_list_of_the_market_outlives_the_memory_of_the_session() {
    let mut b = Bench::new(crate::steam::market::Market::default(), "market", Some("search/570/"));
    b.high = 1384.0;
    let mut starts = Vec::new();
    let wheel = || egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: vec2(0.0, -4000.0), phase: egui::TouchPhase::Move, modifiers: Default::default(), source: egui::MouseWheelSource::Wheel };
    b.draw(vec![egui::Event::PointerMoved(Pos2::new(800.0, 700.0))]);
    for _ in 0..400 {
        b.draw(vec![wheel()]);
        for request in b.commands().into_iter().filter_map(|c| if let Command::WebPage(r) = c { Some(r) } else { None }) {
            let Request::MarketSearch(Query { start, .. }) = request else { continue };
            starts.push(start);
            b.answer(&request, Page::MarketSearch(Found { goods: (start..start + 30).map(|i| good(i, 570)).collect(), total: 30_000, ..Default::default() }));
        }
    }
    // The memory holds 48 pages.
    assert!(starts.len() > 55, "{} pages", starts.len());
    assert!(starts.iter().enumerate().all(|(i, start)| *start == 30 * i as u32), "each page once: {starts:?}");
    assert!(b.has("Thing"));
}

#[test]
fn each_account_has_its_own_offers_and_orders() {
    let mut b = Bench::new(crate::steam::market::Market::default(), "market", None);
    let mine = |b: &mut Bench<_>| {
        Bench::<crate::steam::market::Market>::settle(b);
        b.commands().iter().filter(|c| matches!(c, Command::LoadMyListings)).count()
    };
    assert_eq!((mine(&mut b), mine(&mut b)), (1, 0));
    b.state = client::State { steam_id: 2, ..Default::default() };
    assert_eq!(mine(&mut b), 1);
    b.state.my_listings = Some(Err("Steam answered 500".into()));
    b.press("Try again");
    assert_eq!(b.commands().iter().filter(|c| matches!(c, Command::LoadMyListings)).count(), 1);
}

#[test]
fn support_shows_what_was_played_last() {
    let mut b = Bench::new(support::Support::default(), "support", None);
    let game = |app_id: u32| (app_id, model::OwnedApp { app_id, name: format!("Game {app_id}"), kind: "game".into(), ..Default::default() });
    b.state.apps = Some((1..=9).map(game).collect());
    let played = |app_id: u32| model::PlayerGame { app_id, name: String::new(), playtime_minutes: 1, playtime_2weeks: (app_id == 9) as u64, last_played: Some(if app_id == 4 { 900 } else { app_id as u64 }), icon: None };
    b.state.player_games.insert(1, Ok((1..=9).map(played).collect()));
    let shown: Vec<String> = b.settle().into_iter().map(|t| t.0).filter(|t| t.starts_with("Game ")).collect();
    assert_eq!(shown, ["Game 4", "Game 9", "Game 8", "Game 7"]);
}

/// The hub at `page` with what the demo has, in the Steam interface or in Aurora's own.
fn community(page: &'static str, arg: &str, steam: bool) -> Bench<hub::Hub> {
    let mut b = Bench::new(hub::Hub::default(), page, Some(arg));
    if !steam {
        b.theme = Theme::nevko();
        b.theme.apply(&b.egui);
    }
    b.state.apply(&Event::LoggedIn { steam_id: 76561197960265729, account: "demo".into() });
    crate::demo::groups::events(1_798_000_000).iter().for_each(|e| b.state.apply(e));
    // As if the list of groups had come a while ago.
    b.state.clans_changed = None;
    b
}

impl Bench<hub::Hub> {
    /// What was asked of the hub and changes something.
    fn changes(&mut self) -> Vec<client::hub::Request> {
        use client::hub::Request::*;
        self.commands().into_iter().filter_map(|c| if let Command::Hub(r) = c { Some(r) } else { None }).filter(|r| matches!(r, Reply { .. } | NewTopic { .. } | GroupComment { .. } | JoinGroup { .. } | LeaveGroup { .. } | AnswerGroupInvite { .. })).collect()
    }

    /// The last button with this label, with a glyph before it in Aurora's own form.
    fn tap(&mut self, label: &str) {
        let face = self.settle().into_iter().rfind(|t| t.0 == label || t.0.ends_with(&format!("  {label}"))).map(|t| t.0);
        self.press(&face.unwrap_or_else(|| panic!("no {label}")));
    }

    fn write(&mut self, hint: &str, text: &str) {
        self.press(hint);
        self.draw(vec![egui::Event::Text(text.into())]);
    }

    fn says(&mut self, r: client::hub::Response) {
        self.state.apply(&Event::Hub(r));
    }
}

const TALK: &str = "https://steamcommunity.com/groups/demo-night-owls/discussions/0/4101/";

#[test]
fn an_answer_is_posted_once_and_kept_until_steam_has_taken_it() {
    use client::hub::{Request, Response};
    for steam in [true, false] {
        let mut b = community("thread", TALK, steam);
        b.write("Say something…", "I bring cake");
        b.tap("Post a reply");
        // Pressed again before Steam has said anything.
        assert!(!b.settle().iter().any(|t| t.0 == "Post a reply" && steam), "the button says that it is on its way");
        b.tap("Posting…");
        b.tap("Posting…");
        let sent = b.changes();
        let [Request::Reply { thread_url, target, text }] = &sent[..] else { panic!("{sent:?}") };
        assert_eq!((thread_url.as_str(), target.topic.as_str(), text.as_str()), (TALK, "4101", "I bring cake"));
        b.says(Response::Posted { to: TALK.into(), result: Err("The settings on this account do not allow you to add comments.".into()) });
        assert!(b.has("The settings on this account") && b.has("I bring cake"), "the reason and the text");
        b.tap("Post a reply");
        assert_eq!(b.changes().len(), 1);
        let thread = b.state.hub.threads.get(&client::hub::thread_key(TALK, 1)).cloned().unwrap();
        b.says(Response::Posted { to: TALK.into(), result: Ok(String::new()) });
        b.settle();
        // The discussion is read again, and the field is empty.
        assert!(b.commands().iter().any(|c| matches!(c, Command::Hub(Request::Thread { url, .. }) if url == TALK)));
        b.says(Response::Thread { key: client::hub::thread_key(TALK, 1), result: thread });
        assert!(b.has("Say something…") && !b.has("I bring cake"));
    }
}

#[test]
fn nobody_who_is_signed_out_gets_a_field() {
    for steam in [true, false] {
        let mut b = community("thread", TALK, steam);
        b.state.steam_id = 0;
        assert!(!b.has("Say something…"));
        let mut b = community("discussions", "0/groups/demo-night-owls/discussions/", steam);
        b.state.steam_id = 0;
        if steam {
            b.tap("Start a New Discussion");
        }
        assert!(b.has("Sign in to start a discussion.") && !b.has("Post discussion"));
    }
}

#[test]
fn a_discussion_is_started_in_the_forum_that_was_chosen() {
    use client::hub::{Request, Response};
    for steam in [true, false] {
        let mut b = community("discussions", "0/groups/demo-night-owls/discussions/", steam);
        b.tap("Start a New Discussion");
        b.write(if steam { "Enter a title" } else { "Title" }, "Chess on Sunday");
        b.write("Say something…", "Who [b]plays[/b]?");
        for _ in 0..3 {
            // The words change once it is sent, so the place is what is clicked.
            let label = if b.has("Posting…") { "Posting…" } else { "Post discussion" };
            b.tap(label);
        }
        let sent = b.changes();
        let [Request::NewTopic { key, subject, text, subforum, form }] = &sent[..] else { panic!("{sent:?}") };
        assert_eq!((key.as_str(), subject.as_str(), text.as_str(), subforum), ("0/groups/demo-night-owls/discussions/", "Chess on Sunday", "Who [b]plays[/b]?", &None));
        assert_eq!(form.default_subforum().unwrap().name, "General Discussions");
        let url = "https://steamcommunity.com/groups/demo-night-owls/discussions/0/5001/";
        let to = key.clone();
        b.says(Response::Posted { to, result: Ok(url.into()) });
        b.draw(vec![]);
        assert_eq!(b.follow(), ("thread".into(), Some(url.into())));
    }
}

#[test]
fn a_discussion_leads_to_the_form_for_another_one() {
    let mut b = community("thread", TALK, true);
    b.tap("Start a New Discussion");
    let (page, arg) = b.follow();
    assert_eq!(page, "discussions");
    assert!(arg.is_some_and(|a| a.starts_with("0/groups/demo-night-owls/discussions/")));
    assert!(b.has("Enter a title"), "the form is open there");
}

#[test]
fn a_quote_goes_into_the_answer() {
    let mut b = community("thread", TALK, false);
    b.tap("Quote");
    assert!(b.settle().iter().any(|t| t.0.starts_with("[quote=Juniper;4113]Anything but horror, please. [/quote]")), "the last post has the last button");
}

#[test]
fn the_front_of_a_group_leads_to_its_parts() {
    let mut b = community("group", "103582791429611409", true);
    for text in ["Night Owls", "STEAM GROUP", "ABOUT NIGHT OWLS", "Late games only", "POPULAR DISCUSSIONS", "Which co-op game on Friday?", "Friday session: two teams", "Good games last night!", "Administrators", "1,204", "9 August, 2007", "ASSOCIATED GAMES", "Leave Group"] {
        assert!(b.has(text), "{text}");
    }
    for (label, to) in [
        ("Members", ("group", "103582791429611409/members")),
        ("Announcements", ("group", "103582791429611409/announcements")),
        ("Discussions", ("discussions", "0/groups/demo-night-owls/discussions/")),
        ("Which co-op game on Friday?", ("thread", TALK)),
        ("Hades", ("hub", "1145360")),
    ] {
        let mut b = community("group", "103582791429611409", true);
        // The tab, not the caption of the number at the right.
        let at = b.settle().iter().find(|t| t.0 == label).unwrap_or_else(|| panic!("no {label}")).1.center();
        let button = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
        for event in [egui::Event::PointerMoved(at), button(true), button(false)] {
            b.draw(vec![event]);
        }
        assert_eq!(b.follow(), (to.0.to_string(), Some(to.1.to_string())), "{label}");
    }
}

#[test]
fn a_group_is_joined_and_left_with_one_command_each() {
    use client::community_actions::ClanRelationship as Clan;
    use client::hub::{Join, Request};
    for steam in [true, false] {
        // An id for each form: both tests of it share what is on its way.
        let id = 103582791429900000 + u64::from(steam);
        let mut b = community("group", &id.to_string(), steam);
        let group = client::hub::Group { id, name: "Open House".into(), url: "openhouse".into(), join: Join::Button("Join Group".into()), ..Default::default() };
        b.says(client::hub::Response::Group { key: id.to_string(), result: Ok(group) });
        b.tap("Join Group");
        b.tap("Join Group");
        let sent = b.changes();
        assert!(matches!(&sent[..], [Request::JoinGroup { group, key }] if *group == id && key == "openhouse"), "{sent:?}");
        b.state.clans.insert(id, Clan::Member);
        assert!(!b.has("Join Group"));
        b.tap("Leave Group");
        assert!(b.changes().is_empty() && b.has("Leave this group now?"));
        b.tap("Leave Group");
        b.settle();
        let sent = b.changes();
        assert!(matches!(&sent[..], [Request::LeaveGroup { group }] if *group == id), "{sent:?}");
        b.state.clans.remove(&id);
        b.settle();
    }
}

#[test]
fn members_are_searched_for_and_a_comment_is_written() {
    use client::hub::Request;
    for steam in [true, false] {
        let mut b = community("group", "103582791429611409/members", steam);
        b.settle();
        b.commands();
        b.write("Enter a name or friend code to search...", "nova");
        b.tap("Search");
        b.settle();
        let asked = b.commands();
        assert!(asked.iter().any(|c| matches!(c, Command::Hub(Request::GroupMembers { search, page: 1, .. }) if search == "nova")), "{asked:?}");
        let mut b = community("group", "103582791429611409/comments", steam);
        b.write("Add a comment", "See you");
        b.tap("Post Comment");
        b.tap("Posting…");
        let sent = b.changes();
        assert!(matches!(&sent[..], [Request::GroupComment { text, .. }] if text == "See you"), "{sent:?}");
    }
}

/// An open group that was read, at `tab`, where the account is not a member.
fn open_house(tab: &str, steam: bool) -> (Bench<hub::Hub>, u64) {
    // An id for each form: both share what is on its way.
    let id = 103582791429910000 + u64::from(steam);
    let mut b = community("group", &format!("{id}{tab}"), steam);
    b.says(client::hub::Response::Group { key: id.to_string(), result: Ok(house(id)) });
    (b, id)
}

fn house(id: u64) -> client::hub::Group {
    client::hub::Group { id, name: "Open House".into(), url: "openhouse".into(), join: client::hub::Join::Button("Join Group".into()), ..Default::default() }
}

/// Steam's list of the account's groups, and nothing else in it.
fn listed(b: &mut Bench<hub::Hub>, clans: &[(u64, client::community_actions::ClanRelationship)]) {
    b.state.apply(&Event::Clans(clans.to_vec()));
}

#[test]
fn a_double_click_on_ignore_joins_nothing() {
    use client::community_actions::ClanRelationship as Clan;
    use client::hub::{Request, Response};
    for steam in [true, false] {
        let (mut b, id) = open_house("", steam);
        listed(&mut b, &[(id, Clan::Invited)]);
        b.says(Response::Group { key: id.to_string(), result: Ok(house(id)) });
        b.state.clans_changed = None;
        let all = b.settle();
        let ignore = all.iter().find(|t| t.0.ends_with("Ignore")).expect("the button").1.center();
        b.click(ignore);
        listed(&mut b, &[]);
        b.says(Response::Group { key: id.to_string(), result: Ok(house(id)) });
        for x in [-40.0, -20.0, 0.0, 20.0, 40.0] {
            b.click(ignore + vec2(x, 0.0));
        }
        let sent = b.changes();
        assert!(matches!(&sent[..], [Request::AnswerGroupInvite { accept: false, .. }]), "{sent:?}");
        // A moment later the button is one again.
        b.state.clans_changed = None;
        b.tap("Join Group");
        assert!(matches!(&b.changes()[..], [Request::JoinGroup { key, .. }] if key == "openhouse"));
        b.state.clans.insert(id, Clan::Member);
        b.settle();
    }
}

#[test]
fn a_double_click_on_accept_answers_no_other_invitation() {
    use client::community_actions::ClanRelationship as Clan;
    use client::hub::Request;
    let mut b = Bench::new(community::Community::default(), "community", Some("invites"));
    b.theme = Theme::nevko();
    b.theme.apply(&b.egui);
    let groups = [103582791429910011, 103582791429910012];
    let invited = |b: &mut Bench<community::Community>, list: &[u64]| b.state.apply(&Event::Clans(list.iter().map(|id| (*id, Clan::Invited)).collect()));
    invited(&mut b, &groups);
    b.state.friends.insert(2, model::Relationship::RequestRecipient);
    b.state.clans_changed = None;
    let accept = b.settle().into_iter().find(|t| t.0.ends_with("Accept")).expect("the button").1.center();
    let sent = |b: &mut Bench<community::Community>| b.commands().into_iter().filter(|c| matches!(c, Command::Hub(_) | Command::AddFriend { .. })).collect::<Vec<_>>();
    // The next group moves up to the pointer, and after the last one the friend does.
    for (group, left) in [(groups[0], &groups[1..]), (groups[1], &[])] {
        b.click(accept);
        invited(&mut b, left);
        b.click(accept);
        let sent = sent(&mut b);
        assert!(matches!(&sent[..], [Command::Hub(Request::AnswerGroupInvite { group: g, accept: true })] if *g == group), "{sent:?}");
        // The buttons come back without a move of the pointer.
        b.settle();
        let soon = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let told = soon.clone();
        b.egui.set_request_repaint_callback(move |info| _ = told.fetch_or(!info.delay.is_zero() && info.delay.as_secs() < 2, std::sync::atomic::Ordering::Relaxed));
        b.draw(vec![]);
        assert!(soon.load(std::sync::atomic::Ordering::Relaxed));
        b.state.clans_changed = None;
    }
    b.click(accept);
    assert!(matches!(&sent(&mut b)[..], [Command::AddFriend { steam_id: 2 }]));
}

#[test]
fn a_group_and_its_forums_are_read_again_when_the_account_joins_or_leaves() {
    use client::community_actions::ClanRelationship as Clan;
    use client::hub::{Request, Response};
    for steam in [true, false] {
        let (mut b, id) = open_house("/comments", steam);
        b.settle();
        b.commands();
        assert!(!b.has("Add a comment"));
        for (clans, may_comment) in [(vec![(id, Clan::Member)], true), (vec![], false)] {
            listed(&mut b, &clans);
            b.settle();
            assert!(b.commands().iter().any(|c| matches!(c, Command::Hub(Request::Group { key, .. }) if *key == id.to_string())));
            b.says(Response::Group { key: id.to_string(), result: Ok(client::hub::Group { may_comment, ..house(id) }) });
            assert_eq!(b.has("Add a comment"), may_comment);
        }
        // The same for a discussion of a group, and not for one of a game.
        for (url, again) in [(TALK, true), ("https://steamcommunity.com/app/620/discussions/0/9/", false)] {
            let mut b = community("thread", url, steam);
            b.says(Response::Thread { key: client::hub::thread_key(url, 1), result: Ok(client::hub::Thread { title: "Hello".into(), page_size: 15, ..Default::default() }) });
            b.settle();
            b.commands();
            listed(&mut b, &[(id, Clan::Member)]);
            b.settle();
            assert_eq!(b.commands().iter().any(|c| matches!(c, Command::Hub(Request::Thread { .. }))), again, "{url}");
        }
    }
}

#[test]
fn whether_a_lost_answer_was_posted_can_be_looked_up_here() {
    use client::hub::{Request, Response};
    for steam in [true, false] {
        let mut b = community("thread", TALK, steam);
        let thread = b.state.hub.threads.get(&client::hub::thread_key(TALK, 1)).cloned().unwrap();
        b.write("Say something…", "I bring cake");
        b.tap("Post a reply");
        b.says(Response::Posted { to: TALK.into(), result: Err(client::community_actions::UNSURE.into()) });
        b.settle();
        assert!(b.commands().iter().any(|c| matches!(c, Command::Hub(Request::Thread { url, .. }) if url == TALK)), "the page is read again");
        b.says(Response::Thread { key: client::hub::thread_key(TALK, 1), result: thread });
        assert!(b.has("I bring cake") && b.has("Check whether it was posted"), "the text and the reason stay");
    }
}

#[test]
fn a_refused_text_has_the_keyboard_again() {
    use client::hub::Response;
    for steam in [true, false] {
        let mut b = community("thread", TALK, steam);
        b.write("Say something…", "Hello");
        b.tap("Post a reply");
        b.settle();
        b.says(Response::Posted { to: TALK.into(), result: Err("You are posting too often. Wait a little and try again.".into()) });
        b.settle();
        b.draw(vec![egui::Event::Text(" there".into())]);
        assert!(b.has("Hello there"));
    }
}

#[test]
fn a_text_does_not_wait_for_the_next_account() {
    for (steam, out) in [(true, Event::LoggedOut { reason: String::new() }), (false, Event::LoggedOut { reason: String::new() }), (true, Event::LoginFailed("No".into()))] {
        let mut b = community("thread", TALK, steam);
        let tell = |b: &mut Bench<hub::Hub>, e: Event| {
            let (mut registry, mut actions) = (Registry::default(), Vec::new());
            b.state.apply(&e);
            b.page.on_event(&e, &mut Ctx::new(&b.state, &b.local, &b.theme, 1.0, &b.client, &mut registry, &mut actions));
        };
        let enter = |steam_id| Event::LoggedIn { steam_id, account: "a".into() };
        tell(&mut b, enter(76561197960265729));
        b.write("Say something…", "I bring cake");
        // A connection that comes back is the same account.
        tell(&mut b, enter(76561197960265729));
        assert!(b.has("I bring cake"));
        tell(&mut b, out);
        tell(&mut b, enter(76561197960265730));
        crate::demo::groups::events(1_798_000_000).iter().for_each(|e| b.state.apply(e));
        assert!(b.has("Say something…") && !b.has("I bring cake"));
    }
}

#[test]
fn the_question_before_leaving_goes_with_its_page() {
    for steam in [true, false] {
        let mut b = community("group", "103582791429611409", steam);
        b.tap("Leave Group");
        assert!(b.has("Leave this group now?"));
        for page in ["103582791429611409/members", "103582791429611409"] {
            b.page.on_navigate("group", Some(page));
            assert!(!b.has("Leave this group now?"));
        }
        assert!(b.changes().is_empty());
    }
}

#[test]
fn comments_that_could_not_be_read_can_be_asked_for_again() {
    use client::hub::{Request, Response};
    for steam in [true, false] {
        let (mut b, id) = open_house("/comments", steam);
        b.says(Response::GroupComments { group: id, start: 0, count: 50, result: Err("Steam answered 503".into()) });
        b.settle();
        b.commands();
        b.tap("Try again");
        assert!(b.commands().iter().any(|c| matches!(c, Command::Hub(Request::GroupComments { group, start: 0, count: 50 }) if *group == id)));
    }
}

#[test]
fn a_new_discussion_keeps_its_text_at_the_other_address_of_its_forum() {
    let mut b = community("discussions", "0/groups/demo-night-owls/discussions/", true);
    b.tap("Start a New Discussion");
    b.write("Enter a title", "Chess on Sunday");
    b.page.on_navigate("thread", Some(TALK));
    b.tap("Start a New Discussion");
    assert_eq!(b.follow().1.as_deref(), Some("0/groups/demo-night-owls/discussions/0/"));
    assert!(b.has("Chess on Sunday"));
}

#[test]
fn announcements_out_of_view_are_not_laid_out() {
    use client::hub::{GroupPost, Response};
    for steam in [true, false] {
        let (mut b, id) = open_house("/announcements", steam);
        let post = |i: u32| GroupPost { title: format!("Post {i}"), kind: ::store::events::EventKind::News, time: 1, body: "Words of it.\n".repeat(20), url: format!("https://steamcommunity.com/groups/openhouse/announcements/detail/{i}"), talk: None, likes: 0, comments: 0 };
        b.says(Response::GroupPosts { group: id, offset: 0, result: Ok((0..10).map(post).collect()) });
        b.high = 800.0;
        let titles = |b: &mut Bench<hub::Hub>| b.draw(vec![]).into_iter().map(|t| t.0).filter(|t| t.starts_with("Post ")).collect::<Vec<_>>();
        // Each has a button. All are measured once, then only those near the view are drawn.
        let mut buttons = || {
            b.draw(vec![]);
            b.egui.viewport(|v| v.prev_pass.widgets.layers().map(|(_, all)| all.len()).sum::<usize>())
        };
        let (all, near) = (buttons(), buttons());
        assert!(near + 5 <= all, "{all} and {near}");
        assert_eq!(titles(&mut b)[0], "Post 0");
        b.draw(vec![egui::Event::PointerMoved(Pos2::new(600.0, 500.0))]);
        let wheel = egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: vec2(0.0, -3000.0), phase: egui::TouchPhase::Move, modifiers: Default::default(), source: egui::MouseWheelSource::Wheel };
        b.draw(vec![wheel]);
        (0..20).for_each(|_| drop(b.draw(vec![])));
        let far = titles(&mut b);
        assert!(!far.is_empty() && !far.contains(&"Post 0".to_string()), "{far:?}");
    }
}
