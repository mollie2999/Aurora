//! What a game's page shows beside its news: friends who play it, its trading
//! cards, its DLC, your screenshots, and what you and your friends did in it.
//! Your achievements come with [`crate::Event::Achievements`].
//!
//! Like Steam's own client, this asks when a page is opened, keeps the answer
//! for a while, and shows the last answer while there is no connection. It
//! only reads.

use crate::hub::FileEntry;
use crate::ingame::LocalScreenshot;
use crate::market::Web;
use crate::{Event, Sink, State, offline};
use model::{Achievement, AppId, AppReview, Relationship, SteamId, art};
use net::Connection;
use proto::webui::*;
use proto::{CPlayerGetFriendsGameplayInfoRequest, CPlayerGetFriendsGameplayInfoResponse, CPlayerGetPostedStatusRequest, CPlayerGetPostedStatusResponse};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// What is known about a game's page. `None`: Steam hasn't answered yet.
#[derive(Debug, Clone, Default)]
pub struct GamePage {
    /// As Steam sent it. [`State::friends_of_game`] sorts it for the page.
    pub friends: Option<Gameplay>,
    /// `None` also when the game has no trading cards.
    pub badge: Option<GameBadge>,
    /// The game's DLC in the store. [`State::game_dlc`] adds what you own.
    pub dlc: Option<Vec<GameDlc>>,
    /// Your screenshots of the game on this computer, newest first.
    pub screenshots: Option<Vec<LocalScreenshot>>,
    pub activity: Option<GameActivity>,
    pub more: More,
}

/// How the last [`crate::Command::LoadGameActivity`] goes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum More {
    /// Nothing is on its way.
    #[default]
    Idle,
    Loading,
    /// Why nothing came. The entries stay, and it can be asked again.
    Failed(String),
}

impl GamePage {
    pub(crate) fn apply(&mut self, part: Part) {
        match part {
            Part::Friends(f) => self.friends = Some(f),
            Part::Badge(Some(b)) => self.badge = Some(b),
            Part::Badge(None) => {}
            Part::Dlc(d) => self.dlc = Some(d),
            Part::Screenshots(s) => self.screenshots = Some(s),
            Part::Activity(a) => {
                self.activity = Some(a);
                self.more = More::Idle;
            }
            Part::More(m) => self.more = m,
            Part::OlderActivity { before, page } => {
                self.more = More::Idle;
                // Asked twice: the second answer brings nothing new.
                if let Some(have) = self.activity.as_mut().filter(|a| a.older == Some(before)) {
                    page.entries.into_iter().for_each(|e| have.push(e));
                    have.older = page.older;
                }
            }
        }
    }
}

/// One piece of a [`GamePage`], as it arrives.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum Part {
    Friends(Gameplay),
    /// `None`: Steam sent no cards. That may also be a failure, so a badge
    /// known from before stays, as in Steam's client.
    Badge(Option<GameBadge>),
    Dlc(Vec<GameDlc>),
    #[serde(skip)]
    Screenshots(Vec<LocalScreenshot>),
    /// The newest entries.
    Activity(GameActivity),
    /// The entries up to `before`, to put under the others.
    #[serde(skip)]
    OlderActivity { before: u64, page: GameActivity },
    #[serde(skip)]
    More(More),
}

/// Someone's time in a game.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlayTime {
    pub steam_id: SteamId,
    /// Minutes in the last two weeks.
    pub recent: u32,
    /// Minutes in all.
    pub total: u32,
}

/// Friends and their time in a game, in Steam's groups.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Gameplay {
    /// Playing when Steam answered.
    pub in_game: Vec<PlayTime>,
    pub played_recently: Vec<PlayTime>,
    pub played_ever: Vec<PlayTime>,
    pub owns: Vec<PlayTime>,
    pub in_wishlist: Vec<PlayTime>,
}

/// Your friends as a game's page lists them. Apart from the wishlist, a
/// friend is in one list at most.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FriendsOfGame {
    /// In the game right now; most play time in the last two weeks first.
    pub playing: Vec<PlayTime>,
    /// Played in the last two weeks, same order.
    pub recent: Vec<PlayTime>,
    /// Played before that; most play time first.
    pub earlier: Vec<PlayTime>,
    /// Have the game and never played it, by name.
    pub own: Vec<PlayTime>,
    /// Have the game on their wishlist, by name.
    pub wishlist: Vec<PlayTime>,
}

/// Your progress in a game's trading cards and the badge made of them.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct GameBadge {
    /// 0: not made yet.
    pub level: u32,
    pub max_level: u32,
    /// XP this level gives.
    pub xp: u32,
    /// The highest level is reached: no more cards are needed.
    pub maxed: bool,
    /// Name and picture of the badge you have; empty at level 0.
    pub name: String,
    pub icon: String,
    /// The badge of the next level; empty at the highest one.
    pub next_name: String,
    pub next_xp: u32,
    pub cards: Vec<GameCard>,
}

impl GameBadge {
    /// How many different cards you still miss for the next level.
    pub fn missing(&self) -> usize {
        if self.maxed { 0 } else { self.cards.iter().filter(|c| c.owned == 0).count() }
    }
}

/// A trading card of a game (224 x 261).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct GameCard {
    pub title: String,
    pub image: String,
    /// The large picture the card is made from.
    pub artwork: String,
    /// Name on the Community Market (app 753); empty if it can't be sold.
    pub market_name: String,
    /// How many you have.
    pub owned: u32,
}

/// A DLC of a game, owned or not.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct GameDlc {
    pub app_id: AppId,
    pub name: String,
    /// Header picture (460 x 215).
    pub picture: String,
    pub owned: bool,
    /// When you got it (Unix seconds), if you own it.
    pub added: Option<u64>,
    /// Release date (Unix seconds), 0 if unknown.
    pub released: u64,
    pub coming_soon: bool,
    /// As the store writes it, e.g. "9,99€"; `None` if it isn't for sale.
    pub price: Option<String>,
    /// The price before the discount, during a sale.
    pub full_price: Option<String>,
    /// Percent off.
    pub discount: u8,
}

/// What you and your friends did in a game.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct GameActivity {
    /// Newest first. The news of the game are not in here.
    pub entries: Vec<ActivityEntry>,
    /// There are older entries: send this with
    /// [`crate::Command::LoadGameActivity`]. `None`: this is the end.
    pub older: Option<u64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ActivityEntry {
    pub person: SteamId,
    /// Unix seconds.
    pub time: u64,
    pub what: Activity,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub enum Activity {
    #[default]
    FirstPlayed,
    AddedToLibrary,
    AddedToWishlist,
    /// Unlocked that day. `hidden` ones may spoil the game for whoever
    /// doesn't have them.
    Achievements(Vec<Achievement>),
    /// Shared that day. `image` is the full size, `preview` a smaller one.
    Screenshots(Vec<FileEntry>),
    Videos(Vec<FileEntry>),
    /// Wrote a status about the game.
    Status(String),
    Reviewed(AppReview),
}

const DAY: u64 = 86_400;

impl GameActivity {
    /// Add an entry older than the others. Like Steam, what somebody unlocks
    /// or shares in one day is one entry (days are UTC, as in `ui::date`).
    fn push(&mut self, new: ActivityEntry) {
        for old in self.entries.iter_mut().filter(|o| o.person == new.person && o.time / DAY == new.time / DAY) {
            match (&mut old.what, &new.what) {
                (Activity::Achievements(have), Activity::Achievements(more)) => return have.extend(more.iter().cloned()),
                (Activity::Screenshots(have), Activity::Screenshots(more)) | (Activity::Videos(have), Activity::Videos(more)) => {
                    return have.extend(more.iter().cloned());
                }
                (Activity::AddedToLibrary, Activity::AddedToLibrary) | (Activity::AddedToWishlist, Activity::AddedToWishlist) => return,
                _ => {}
            }
        }
        self.entries.push(new);
    }
}

impl State {
    /// Friends for a game's page. Who is playing is live; the times are from
    /// when the page was loaded.
    pub fn friends_of_game(&self, app_id: AppId) -> FriendsOfGame {
        if self.closed(model::parental::Feature::Friends) {
            return Default::default();
        }
        let none = Gameplay::default();
        let known = self.game_pages.get(&app_id).and_then(|p| p.friends.as_ref()).unwrap_or(&none);
        let everyone = || [&known.in_game, &known.played_recently, &known.played_ever, &known.owns].into_iter().flatten();
        let mut listed = HashSet::new();
        let playing = self
            .friends_playing(app_id)
            .iter()
            .map(|p| everyone().find(|t| t.steam_id == p.steam_id).copied().unwrap_or(PlayTime { steam_id: p.steam_id, ..Default::default() }))
            .collect();
        let friend = |t: &&PlayTime| self.friends.get(&t.steam_id) == Some(&Relationship::Friend);
        let sorted = |mut list: Vec<PlayTime>, time: fn(&PlayTime) -> (u32, u32)| {
            list.sort_by_cached_key(|t| (std::cmp::Reverse(time(t)), self.persona(t.steam_id).display_name().to_lowercase()));
            list
        };
        let mut group = |mut list: Vec<PlayTime>, time| {
            list.retain(|t| listed.insert(t.steam_id));
            sorted(list, time)
        };
        FriendsOfGame {
            playing: group(playing, |t| (t.recent, t.total)),
            recent: group(known.in_game.iter().chain(&known.played_recently).filter(friend).copied().collect(), |t| (t.recent, t.total)),
            earlier: group(known.played_ever.iter().filter(friend).copied().collect(), |t| (t.total, 0)),
            own: group(known.owns.iter().filter(friend).copied().collect(), |_| (0, 0)),
            wishlist: sorted(known.in_wishlist.iter().filter(friend).copied().collect(), |_| (0, 0)),
        }
    }

    /// A game's DLC: yours first, the newest purchase on top, then the ones
    /// in the store, the newest release on top. DLC without a store page
    /// (Dota 2's Vulkan support) is left out, as on Steam's page.
    pub fn game_dlc(&self, app_id: AppId) -> Vec<GameDlc> {
        let mut out = self.game_pages.get(&app_id).and_then(|p| p.dlc.clone()).unwrap_or_default();
        if let Some(apps) = &self.apps {
            for app in apps.values().filter(|a| a.is_dlc() && a.parent == Some(app_id) && a.store_assets) {
                if !out.iter().any(|d| d.app_id == app.app_id) {
                    out.push(GameDlc { app_id: app.app_id, name: app.name.clone(), picture: art::header(app.app_id), ..Default::default() });
                }
            }
            for d in &mut out {
                let app = apps.get(&d.app_id);
                d.owned = app.is_some();
                d.added = app.and_then(|a| a.acquired_at);
            }
        }
        out.sort_by_cached_key(|d| (!d.owned, std::cmp::Reverse((d.added, d.released)), d.name.to_lowercase()));
        out
    }
}

/// The blocks that are asked for on their own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Block {
    Friends,
    Achievements,
    Badge,
    Dlc,
    Screenshots,
    Activity,
}

impl Block {
    /// How long an answer counts as fresh. Steam's client keeps achievements
    /// for ten minutes, friends and cards for an hour.
    fn keep(self) -> Duration {
        Duration::from_secs(match self {
            Block::Screenshots => 60, // read from the disk
            Block::Achievements => 10 * 60,
            _ => 60 * 60,
        })
    }
}

/// After a failure, when to ask again while the page is open.
const RETRY: Duration = Duration::from_secs(5 * 60);

/// What was asked for the pages of games.
#[derive(Clone, Default)]
pub(crate) struct Asked {
    /// When each block may be asked again.
    next: Arc<Mutex<HashMap<(AppId, Block), Instant>>>,
    /// The pages of older activity that are on their way.
    older: Arc<Mutex<HashSet<(AppId, u64)>>>,
}

impl Asked {
    /// Whether to ask now. If so, not again while the answer is fresh.
    pub fn due(&self, app_id: AppId, block: Block, now: Instant) -> bool {
        let mut next = self.next.lock().unwrap();
        let due = next.get(&(app_id, block)).is_none_or(|at| now >= *at);
        if due {
            next.insert((app_id, block), now + block.keep());
        }
        due
    }

    /// Achievements are asked for by other pages too: that leaves no mark here.
    pub fn failed(&self, app_id: AppId, block: Block, now: Instant) {
        if let Some(next) = self.next.lock().unwrap().get_mut(&(app_id, block)) {
            *next = now + RETRY;
        }
    }

    /// Nothing was asked for this game yet.
    pub fn first(&self, app_id: AppId) -> bool {
        !self.next.lock().unwrap().keys().any(|(app, _)| *app == app_id)
    }

    /// Ask again for this game: it was just played.
    pub fn forget(&self, app_id: AppId) {
        self.next.lock().unwrap().retain(|(app, _), _| *app != app_id);
    }

    /// The currency or the country changed: ask again for what has prices.
    pub fn forget_prices(&self) {
        self.next.lock().unwrap().retain(|(_, block), _| *block != Block::Dlc);
    }

    pub fn clear(&self) {
        self.next.lock().unwrap().clear();
    }

    /// Load the activity up to `before`, unless that is already running.
    pub async fn older_activity(&self, conn: &Connection, me: SteamId, app_id: AppId, language: &str, before: u64, sink: &Sink) {
        if !self.older.lock().unwrap().insert((app_id, before)) {
            return;
        }
        sink(Event::GamePage { steam_id: me, app_id, part: Part::More(More::Loading) });
        let part = match activity(conn, app_id, language, Some(before)).await {
            Ok(page) => Part::OlderActivity { before, page },
            Err(e) => {
                tracing::info!("older activity in {app_id}: {e}");
                Part::More(More::Failed(e))
            }
        };
        self.older.lock().unwrap().remove(&(app_id, before));
        sink(Event::GamePage { steam_id: me, app_id, part });
    }
}

fn saved_path(me: SteamId, app_id: AppId, block: &str) -> std::path::PathBuf {
    offline::dir(me).join("pages").join(format!("{app_id}-{block}.json"))
}

/// Keep an answer for the next time the page is opened without a connection.
pub(crate) fn save(me: SteamId, app_id: AppId, part: &Part) {
    let name = match part {
        Part::Friends(_) => "friends",
        Part::Badge(Some(_)) => "badge",
        Part::Dlc(_) => "dlc",
        Part::Activity(_) => "activity",
        Part::Badge(None) | Part::Screenshots(_) | Part::OlderActivity { .. } | Part::More(_) => return,
    };
    offline::write(&saved_path(me, app_id, name), part);
}

pub(crate) fn save_achievements(me: SteamId, app_id: AppId, list: &[Achievement]) {
    if !list.is_empty() {
        offline::write(&saved_path(me, app_id, "achievements"), &list);
    }
}

/// The answers of the last time, until (or in place of) new ones.
pub(crate) fn send_saved(me: SteamId, app_id: AppId, sink: &Sink) {
    if let Some(list) = offline::read(&saved_path(me, app_id, "achievements")) {
        sink(Event::Achievements { steam_id: me, app_id, result: Ok(list) });
    }
    for name in ["friends", "badge", "dlc", "activity"] {
        if let Some(part) = offline::read(&saved_path(me, app_id, name)) {
            sink(Event::GamePage { steam_id: me, app_id, part });
        }
    }
}

pub(crate) async fn friends(conn: &Connection, app_id: AppId) -> Result<Part, String> {
    let req = CPlayerGetFriendsGameplayInfoRequest { appid: Some(app_id), include_family_licenses: Some(true) };
    let r: CPlayerGetFriendsGameplayInfoResponse = conn.call("Player.GetFriendsGameplayInfo#1", &req).await.map_err(|e| e.to_string())?;
    Ok(Part::Friends(gameplay(&r)))
}

fn gameplay(r: &CPlayerGetFriendsGameplayInfoResponse) -> Gameplay {
    let list = |l: &[proto::c_player_get_friends_gameplay_info_response::FriendsGameplayInfo]| {
        l.iter().map(|f| PlayTime { steam_id: f.steamid(), recent: f.minutes_played(), total: f.minutes_played_forever() }).collect()
    };
    Gameplay {
        in_game: list(&r.in_game),
        played_recently: list(&r.played_recently),
        played_ever: list(&r.played_ever),
        owns: list(&r.owns),
        in_wishlist: list(&r.in_wishlist),
    }
}

/// The address and the answer are the ones Steam's client uses for its page.
pub(crate) async fn badge(web: &Web, app_id: AppId, language: &str) -> Result<Part, String> {
    let url = format!("https://steamcommunity.com/profiles/{}/ajaxgetbadgeinfo/{app_id}/?l={language}", web.me);
    read_badge(&crate::market::page(web, &url).await?).map(Part::Badge)
}

fn read_badge(body: &str) -> Result<Option<GameBadge>, String> {
    let v: Value = serde_json::from_str(body).map_err(|_| "Steam didn't send the badge".to_string())?;
    match v["eresult"].as_i64() {
        Some(code) if code != 1 => Err(net::eresult::describe(code as i32, "")),
        _ => Ok(parse_badge(&v)),
    }
}

/// `None`: there are no cards in the answer.
fn parse_badge(v: &Value) -> Option<GameBadge> {
    let b = v.get("badgedata")?;
    let num = |v: &Value| v.as_u64().or_else(|| v.as_str()?.parse().ok()).unwrap_or(0) as u32;
    let text = |v: &Value| v.as_str().unwrap_or_default().to_string();
    let cards: Vec<GameCard> = b["rgCards"]
        .as_array()?
        .iter()
        .map(|c| GameCard {
            title: Some(text(&c["title"])).filter(|t| !t.is_empty()).unwrap_or_else(|| text(&c["name"])),
            image: text(&c["imgurl"]),
            artwork: text(&c["arturl"]),
            market_name: text(&c["markethash"]),
            owned: num(&c["owned"]),
        })
        .collect();
    (!cards.is_empty()).then(|| GameBadge {
        level: num(&b["level"]),
        max_level: num(&b["maxlevel"]),
        xp: num(&b["xp"]),
        maxed: b["bMaxed"].as_bool().unwrap_or_else(|| num(&b["bMaxed"]) > 0),
        name: text(&b["name"]),
        icon: text(&b["iconurl"]),
        next_name: text(&b["nextlevelname"]),
        next_xp: num(&b["nextlevelxp"]),
        cards,
    })
}

pub(crate) async fn dlc(country: &str, app_id: AppId, language: &str) -> Result<Part, String> {
    let store = ::store::StoreClient::new(country, language);
    let mut ids = store.details(app_id).await.map_err(|e| e.to_string())?.dlc;
    // shortcut: one request, so at most 100 DLC. The page shows a handful;
    // ask for the rest if a view ever lists them all.
    ids.truncate(100);
    let items = if ids.is_empty() { Vec::new() } else { store.items(&ids).await.map_err(|e| e.to_string())? };
    Ok(Part::Dlc(
        items
            .into_iter()
            .filter(|i| !i.name.is_empty())
            .map(|i| GameDlc {
                app_id: i.app_id,
                name: i.name,
                picture: i.header,
                owned: false,
                added: None,
                released: i.released,
                coming_soon: i.coming_soon,
                price: i.formatted_price,
                full_price: i.formatted_original,
                discount: i.price.discount,
            })
            .collect(),
    ))
}

/// Entries of one answer, as many as Steam's client asks for.
const ACTIVITY_COUNT: usize = 100;
/// Each status is a request of its own.
const STATUSES_AT_ONCE: usize = 8;

/// A page of the activity: the newest, or what came up to `before`.
pub(crate) async fn activity(conn: &Connection, app_id: AppId, language: &str, before: Option<u64>) -> Result<GameActivity, String> {
    let r: CUserNewsGetUserNewsResponse = conn.call("UserNews.GetUserNews#1", &news_request(app_id, language, before)).await.map_err(|e| e.to_string())?;
    let (mut entries, older) = read_news(app_id, r);

    // Files, reviews and statuses come as numbers only.
    let files: Vec<u64> = entries.iter().flat_map(|e| files_of(&e.what)).map(|f| f.id).collect();
    let writers: Vec<SteamId> = entries.iter().filter(|e| matches!(e.what, Activity::Reviewed(_))).map(|e| e.person).collect();
    let posted: Vec<(SteamId, u64)> = entries.iter().filter(|e| matches!(e.what, Activity::Status(_))).map(|e| (e.person, e.time)).collect();
    // An answer without them would replace the entries known from before.
    let (files, reviews, statuses) = tokio::try_join!(
        async { if files.is_empty() { Ok(Vec::new()) } else { crate::hub::file_entries(conn, files, language).await } },
        reviews(conn, app_id, writers),
        statuses(conn, &posted),
    )?;
    let details = Details {
        files: files.into_iter().map(|f| (f.id, f)).collect(),
        reviews: reviews.into_iter().map(|r| (r.author, r)).collect(),
        statuses,
    };
    entries.retain_mut(|e| details.fill(e));

    let mut out = GameActivity { entries: Vec::new(), older };
    entries.into_iter().for_each(|e| out.push(e));
    Ok(out)
}

fn news_request(app_id: AppId, language: &str, before: Option<u64>) -> CUserNewsGetUserNewsRequest {
    CUserNewsGetUserNewsRequest {
        count: Some(ACTIVITY_COUNT as u32),
        starttime: Some(0),
        endtime: Some(before.unwrap_or(0) as u32),
        language: Some(language.to_string()),
        // Achievements, games played or added, wishlist, reviews,
        // screenshots, videos, statuses. The game's own news (1 << 17) come
        // from the store.
        filterflags: Some(2 | 4 | 128 | 256 | 512 | 1024 | 4096),
        filterappid: Some(app_id),
    }
}

/// What the numbers in an entry stand for. An entry without its details
/// (deleted, or private) isn't shown.
#[derive(Default)]
struct Details {
    files: HashMap<u64, FileEntry>,
    reviews: HashMap<SteamId, AppReview>,
    statuses: HashMap<(SteamId, u64), String>,
}

impl Details {
    fn fill(&self, e: &mut ActivityEntry) -> bool {
        match &mut e.what {
            Activity::Screenshots(list) | Activity::Videos(list) => {
                *list = list.iter().filter_map(|f| self.files.get(&f.id).cloned()).collect();
                !list.is_empty()
            }
            Activity::Reviewed(r) => self.reviews.get(&e.person).map(|full| *r = full.clone()).is_some(),
            Activity::Status(s) => self.statuses.get(&(e.person, e.time)).map(|text| *s = text.clone()).is_some(),
            Activity::Achievements(list) => !list.is_empty(),
            Activity::FirstPlayed | Activity::AddedToLibrary | Activity::AddedToWishlist => true,
        }
    }
}

fn files_of(what: &Activity) -> &[FileEntry] {
    match what {
        Activity::Screenshots(f) | Activity::Videos(f) => f,
        _ => &[],
    }
}

/// The entries of an answer, newest first, and where the next page starts.
fn read_news(app_id: AppId, r: CUserNewsGetUserNewsResponse) -> (Vec<ActivityEntry>, Option<u64>) {
    let mut news = r.news;
    news.sort_by_key(|e| std::cmp::Reverse(e.eventtime()));
    let older = news.last().filter(|_| news.len() >= ACTIVITY_COUNT).map(|e| u64::from(e.eventtime()).saturating_sub(1));
    let known: HashMap<&str, _> =
        r.achievement_display_data.iter().filter(|d| d.appid() == app_id).flat_map(|d| &d.achievements).map(|a| (a.name(), a)).collect();
    let file = |e: &CUserNewsEvent| vec![FileEntry { id: e.publishedfileid(), ..Default::default() }];
    let entries = news
        .iter()
        .filter_map(|e| {
            let what = match e.eventtype() {
                2 => Activity::Achievements(
                    e.achievement_names
                        .iter()
                        .filter_map(|n| known.get(n.as_str()))
                        .map(|a| Achievement {
                            name: a.display_name().to_string(),
                            description: a.display_description().to_string(),
                            icon: achievement_image(app_id, a.icon()),
                            icon_gray: String::new(),
                            hidden: a.hidden(),
                            unlocked: true,
                            unlock_time: e.eventtime().into(),
                            global_percent: a.unlocked_pct(),
                        })
                        .collect(),
                ),
                3 => Activity::AddedToLibrary,
                9 => Activity::AddedToWishlist,
                10 => Activity::Reviewed(AppReview::default()),
                13 => Activity::Screenshots(file(e)),
                14 => Activity::Videos(file(e)),
                16 => Activity::Status(String::new()),
                30 => Activity::FirstPlayed,
                _ => return None,
            };
            Some(ActivityEntry { person: e.steamid_actor(), time: e.eventtime().into(), what })
        })
        .collect();
    (entries, older)
}

/// The reviews of a game by these people. One who wrote none can have an empty one, with the number 0.
pub(crate) async fn reviews(conn: &Connection, app_id: AppId, writers: Vec<SteamId>) -> Result<Vec<AppReview>, String> {
    use c_user_reviews_get_individual_recommendations_request::RecommendationRequest;
    if writers.is_empty() {
        return Ok(Vec::new());
    }
    let requests = writers.into_iter().map(|id| RecommendationRequest { steamid: Some(id), appid: Some(app_id) }).collect();
    let r: CUserReviewsGetIndividualRecommendationsResponse = conn
        .call("UserReviews.GetIndividualRecommendations#1", &CUserReviewsGetIndividualRecommendationsRequest { requests })
        .await
        .map_err(|e| e.to_string())?;
    Ok(r.recommendations.iter().map(review).collect())
}

/// The texts of statuses, by writer and time, a few at a time. One that was
/// deleted, or that Steam refuses to show, is left out.
async fn statuses(conn: &Connection, posted: &[(SteamId, u64)]) -> Result<HashMap<(SteamId, u64), String>, String> {
    let mut out = HashMap::new();
    for some in posted.chunks(STATUSES_AT_ONCE) {
        let answers = some.iter().map(|&(steam_id, time)| async move {
            let req = CPlayerGetPostedStatusRequest { steamid: Some(steam_id), postid: Some(time) };
            conn.call::<_, CPlayerGetPostedStatusResponse>("Player.GetPostedStatus#1", &req).await
        });
        for (key, answer) in some.iter().zip(futures_util::future::join_all(answers).await) {
            match answer {
                Ok(s) if s.deleted() => {}
                Ok(s) => {
                    out.insert(*key, s.status_text().to_string());
                }
                Err(e) if is_refusal(&e) => tracing::info!("status {key:?}: {e}"),
                Err(e) => return Err(e.to_string()),
            }
        }
    }
    Ok(out)
}

/// Steam said no, as opposed to no answer or a busy server.
fn is_refusal(e: &net::Error) -> bool {
    use net::eresult::*;
    // NoConnection, Busy and Timeout have no name there.
    matches!(e, net::Error::EResult(code, _) if !matches!(*code, 3 | 10 | 16 | SERVICE_UNAVAILABLE | TRY_ANOTHER_CM | RATE_LIMIT_EXCEEDED))
}

fn review(r: &RecommendationDetails) -> AppReview {
    AppReview {
        id: r.recommendationid().to_string(),
        author: r.steamid(),
        minutes_played: r.playtime_forever().max(0) as u64,
        minutes_at_review: r.playtime_at_review().max(0) as u64,
        recommended: r.voted_up(),
        text: r.review().trim().to_string(),
        created: r.time_created().into(),
        helpful: r.votes_up(),
        funny: r.votes_funny(),
        early_access: r.written_during_early_access(),
        free: r.received_compensation(),
    }
}

/// The address of an achievement's icon; Steam only sends the file name.
fn achievement_image(app_id: AppId, file: &str) -> String {
    if file.is_empty() { String::new() } else { format!("https://shared.akamai.steamstatic.com/community_assets/images/apps/{app_id}/{file}") }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use model::{OwnedApp, Persona};
    use proto::Message;

    const APP: AppId = 1145360;
    const NOON: u32 = 20_000 * 86_400 + 43_200;

    fn page(app_id: AppId, part: Part) -> Event {
        Event::GamePage { steam_id: 0, app_id, part }
    }

    #[test]
    fn a_late_answer_for_another_account_is_dropped() {
        let level = |steam_id, level| Event::GamePage { steam_id, app_id: APP, part: Part::Badge(Some(GameBadge { level, ..Default::default() })) };
        let list = |steam_id| Event::Achievements { steam_id, app_id: APP, result: Ok(vec![Achievement::default()]) };
        let mut state = State::default();
        state.apply(&Event::LoggedIn { steam_id: 20, account: "first".into() });
        state.apply(&level(20, 5));
        state.apply(&list(20));
        assert!(state.game_pages.contains_key(&APP) && state.achievements.contains_key(&APP));

        state.apply(&Event::LoggedOut { reason: String::new() });
        state.apply(&level(20, 5));
        state.apply(&Event::LoggedIn { steam_id: 30, account: "second".into() });
        state.apply(&level(20, 5));
        state.apply(&list(20));
        assert!(state.game_pages.is_empty() && state.achievements.is_empty() && state.achievement_list.get(&APP).is_none());
        state.apply(&level(30, 1));
        assert_eq!(state.game_pages[&APP].badge.as_ref().unwrap().level, 1);
    }

    fn event(kind: u32, person: SteamId, time: u32) -> CUserNewsEvent {
        CUserNewsEvent { eventtype: Some(kind), eventtime: Some(time), steamid_actor: Some(person), ..Default::default() }
    }

    // Written by hand from the field numbers and types in Steam's own interface.
    #[test]
    fn activity_is_asked_and_read_the_way_steam_writes_it() {
        assert_eq!(
            news_request(620, "french", Some(1_700_000_000)).encode_to_vec(),
            [&[0x08, 100, 0x10, 0, 0x18, 0x80, 0xe2, 0xcf, 0xaa, 0x06, 0x22, 6][..], b"french", &[0x28, 0x86, 0x2f, 0x30, 0xec, 0x04]].concat()
        );
        // One event: type 2, a time, the actor as fixed64, one achievement.
        let news = [&[0x08, 2, 0x10, 0x80, 0xe2, 0xcf, 0xaa, 0x06, 0x19, 1, 0, 0, 0, 1, 0, 0x10, 0x01, 0x42, 3][..], b"ACH"].concat();
        // Its texts: name, shown name, description, icon, share of players (50.0).
        let ach = [&[0x0a, 3][..], b"ACH", &[0x12, 4], b"Wake", &[0x1a, 2], b"Up", &[0x22, 5], b"a.jpg", &[0x2d, 0, 0, 0x48, 0x42]].concat();
        let data = [&[0x08, 0xec, 0x04, 0x12, ach.len() as u8][..], &ach].concat();
        let bytes = [&[0x0a, news.len() as u8][..], &news, &[0x12, data.len() as u8], &data].concat();

        let (entries, older) = read_news(620, CUserNewsGetUserNewsResponse::decode(&bytes[..]).unwrap());
        assert_eq!(older, None);
        assert_eq!((entries[0].person, entries[0].time), (76561197960265729, 1_700_000_000));
        let Activity::Achievements(list) = &entries[0].what else { panic!("{entries:?}") };
        assert_eq!((list[0].name.as_str(), list[0].description.as_str(), list[0].global_percent), ("Wake", "Up", 50.0));
        assert!(list[0].unlocked && list[0].icon.ends_with("/apps/620/a.jpg"));
    }

    #[test]
    fn a_day_of_one_person_is_one_entry() {
        let shot = |id, time| CUserNewsEvent { publishedfileid: Some(id), ..event(13, 7, time) };
        let news = vec![
            event(30, 7, NOON - 86_400),
            shot(1, NOON),
            shot(2, NOON + 60),
            shot(3, NOON - 86_400), // the day before
            shot(4, NOON + 90),     // deleted since: no details
            event(16, 8, NOON),
            event(16, 9, NOON), // deleted status
            event(10, 8, NOON + 5),
            event(1002, 8, NOON), // the game's own news
        ];
        let (mut entries, _) = read_news(APP, CUserNewsGetUserNewsResponse { news, ..Default::default() });
        let details = Details {
            files: [1, 2, 3].map(|id| (id, FileEntry { id, title: format!("shot {id}"), ..Default::default() })).into(),
            reviews: [(8, AppReview { author: 8, recommended: true, ..Default::default() })].into(),
            statuses: [((8, NOON.into()), "gg".to_string())].into(),
        };
        entries.retain_mut(|e| details.fill(e));
        let mut out = GameActivity::default();
        entries.into_iter().for_each(|e| out.push(e));

        let short = |e: &ActivityEntry| match &e.what {
            Activity::Screenshots(l) => format!("{} shots {:?}", e.person, l.iter().map(|f| f.title.as_str()).collect::<Vec<_>>()),
            Activity::Status(s) => format!("{} says {s}", e.person),
            Activity::Reviewed(r) => format!("{} reviewed {}", e.person, r.recommended),
            other => format!("{} {other:?}", e.person),
        };
        assert_eq!(out.entries.iter().map(short).collect::<Vec<_>>(), [
            r#"7 shots ["shot 2", "shot 1"]"#,
            "8 reviewed true",
            "8 says gg",
            "7 FirstPlayed",
            r#"7 shots ["shot 3"]"#,
        ]);
    }

    /// Steam's side of a connection: `answer` turns a method into a result
    /// code and a body. Also returns the most requests that waited at once.
    pub(crate) fn steam(answer: impl Fn(&str) -> (i32, Vec<u8>) + Send + 'static) -> (Connection, Arc<Mutex<usize>>) {
        let (conn, mut sent) = Connection::loopback();
        let (steam, most) = (conn.clone(), Arc::new(Mutex::new(0)));
        let seen = most.clone();
        tokio::spawn(async move {
            let mut asked = Vec::new();
            while sent.recv_many(&mut asked, 1000).await > 0 {
                let mut most = seen.lock().unwrap();
                *most = asked.len().max(*most);
                for bytes in asked.drain(..) {
                    let mut p = net::Packet::decode(&bytes).unwrap().unwrap();
                    let (code, body) = answer(p.header.target_job_name());
                    p.header = proto::CMsgProtoBufHeader { jobid_target: p.header.jobid_source, eresult: Some(code), ..Default::default() };
                    steam.receive(net::Packet { body, ..p });
                }
            }
        });
        (conn, most)
    }

    #[tokio::test]
    async fn activity_without_its_details_is_a_failure() {
        let load = async |refused: &'static str, code| {
            let (conn, _) = steam(move |method| {
                let shot = CUserNewsEvent { publishedfileid: Some(5), ..event(13, 7, NOON) };
                let news = vec![shot, event(10, 8, NOON - 1), event(16, 9, NOON - 2), event(30, 9, NOON - 3)];
                let body = match method {
                    m if m.starts_with(refused) => return (code, Vec::new()),
                    "UserNews.GetUserNews#1" => CUserNewsGetUserNewsResponse { news, ..Default::default() }.encode_to_vec(),
                    "Player.GetPostedStatus#1" => CPlayerGetPostedStatusResponse { status_text: Some("gg".into()), ..Default::default() }.encode_to_vec(),
                    "UserReviews.GetIndividualRecommendations#1" => {
                        let recommendations = vec![RecommendationDetails { steamid: Some(8), ..Default::default() }];
                        CUserReviewsGetIndividualRecommendationsResponse { recommendations }.encode_to_vec()
                    }
                    _ => Vec::new(), // the screenshot was deleted
                };
                (1, body)
            });
            activity(&conn, APP, "english", None).await.map(|a| a.entries.len())
        };
        assert_eq!(load("nothing", 1).await, Ok(3));
        for method in ["UserNews.", "PublishedFile.", "UserReviews.", "Player."] {
            assert!(load(method, 84).await.is_err(), "{method}");
        }
        assert_eq!(load("Player.", 15).await, Ok(2), "one status that Steam doesn't show");
    }

    #[tokio::test]
    async fn statuses_are_asked_a_few_at_a_time() {
        let (conn, most) = steam(|_| (1, CPlayerGetPostedStatusResponse { status_text: Some("gg".into()), ..Default::default() }.encode_to_vec()));
        let posted: Vec<_> = (0..100).map(|i| (7, i)).collect();
        assert_eq!(statuses(&conn, &posted).await.unwrap().len(), 100);
        assert_eq!(*most.lock().unwrap(), STATUSES_AT_ONCE);
    }

    #[test]
    fn older_entries_go_under_the_others_once() {
        let full = (0..ACTIVITY_COUNT as u32).map(|i| event(30, 100 + u64::from(i), NOON - i)).collect();
        let (entries, older) = read_news(APP, CUserNewsGetUserNewsResponse { news: full, ..Default::default() });
        let before = u64::from(NOON) - ACTIVITY_COUNT as u64;
        assert_eq!(older, Some(before));

        let mut state = State::default();
        state.apply(&page(APP, Part::Activity(GameActivity { entries, older })));
        let more = page(APP, Part::OlderActivity {
            before,
            page: GameActivity { entries: vec![ActivityEntry { person: 5, time: 10, what: Activity::AddedToWishlist }], older: None },
        });
        state.apply(&more);
        state.apply(&more); // the button was pressed twice
        let have = state.game_pages[&APP].activity.as_ref().unwrap();
        assert_eq!((have.entries.len(), have.entries.last().unwrap().person, have.older), (ACTIVITY_COUNT + 1, 5, None));
    }

    #[tokio::test]
    async fn older_activity_is_asked_once_at_a_time_and_says_how_it_went() {
        let (busy, asked) = (Arc::new(Mutex::new(true)), Arc::new(Mutex::new(0)));
        let (b, a) = (busy.clone(), asked.clone());
        let (conn, _) = steam(move |_| {
            *a.lock().unwrap() += 1;
            let news = vec![event(30, 9, 50)];
            (if *b.lock().unwrap() { 84 } else { 1 }, CUserNewsGetUserNewsResponse { news, ..Default::default() }.encode_to_vec())
        });
        let state = Arc::new(Mutex::new(State::default()));
        state.lock().unwrap().apply(&page(APP, Part::Activity(GameActivity { entries: Vec::new(), older: Some(60) })));
        let (s, went) = (state.clone(), Arc::new(Mutex::new(Vec::new())));
        let w = went.clone();
        let sink: Sink = Arc::new(move |e| {
            let mut state = s.lock().unwrap();
            state.apply(&e);
            w.lock().unwrap().push(state.game_pages[&APP].more.clone());
        });
        let pages = Asked::default();
        let load = || pages.older_activity(&conn, 0, APP, "english", 60, &sink);
        tokio::join!(load(), load(), load());
        assert_eq!(*asked.lock().unwrap(), 1, "three frames, one request");
        assert!(matches!(went.lock().unwrap()[..], [More::Loading, More::Failed(_)]));

        *busy.lock().unwrap() = false;
        load().await;
        assert!(matches!(went.lock().unwrap()[2..], [More::Loading, More::Idle]));
        let state = state.lock().unwrap();
        let have = state.game_pages[&APP].activity.as_ref().unwrap();
        assert_eq!((have.entries.len(), have.older), (1, None));
    }

    #[test]
    fn friends_are_grouped_like_steam_groups_them() {
        use proto::c_player_get_friends_gameplay_info_response::FriendsGameplayInfo;
        let f = |id, recent, total| FriendsGameplayInfo { steamid: Some(id), minutes_played: Some(recent), minutes_played_forever: Some(total) };
        let answer = CPlayerGetFriendsGameplayInfoResponse {
            in_game: vec![f(1, 30, 900), f(2, 45, 50)],
            played_recently: vec![f(3, 60, 70), f(4, 60, 80), f(99, 500, 500)],
            played_ever: vec![f(5, 0, 10), f(6, 0, 4000)],
            owns: vec![f(8, 0, 0), f(7, 0, 0), f(6, 0, 4000)],
            in_wishlist: vec![f(9, 0, 0), f(3, 60, 70)],
            ..Default::default()
        };
        let mut state = State::default();
        // 99 isn't a friend any more; 10 started the game after the answer.
        state.friends = (1..=10).map(|id| (id, Relationship::Friend)).chain([(99, Relationship::Blocked)]).collect();
        let persona = |id: SteamId| Persona {
            steam_id: id,
            name: format!("friend {id:02}"),
            game_app_id: matches!(id, 1 | 10).then_some(APP),
            ..Default::default()
        };
        state.personas = (1..=10).map(|id| (id, persona(id))).collect();
        assert_eq!(state.friends_of_game(APP).playing.len(), 2, "who plays is known before Steam answers");

        state.apply(&page(APP, Part::Friends(gameplay(&answer))));
        let g = state.friends_of_game(APP);
        let ids = |l: &[PlayTime]| l.iter().map(|t| t.steam_id).collect::<Vec<_>>();
        assert_eq!(ids(&g.playing), [1, 10]);
        assert_eq!((g.playing[0].recent, g.playing[0].total), (30, 900));
        assert_eq!(ids(&g.recent), [4, 3, 2], "2 has stopped playing since");
        assert_eq!(ids(&g.earlier), [6, 5]);
        assert_eq!(ids(&g.own), [7, 8]);
        assert_eq!(ids(&g.wishlist), [3, 9]);
        assert_eq!(state.friends_of_game(620), FriendsOfGame::default());
    }

    // The fields Steam's interface reads from the answer, with invented values.
    #[test]
    fn badge_and_cards_are_read() {
        let v = serde_json::json!({ "eresult": 1, "badgedata": {
            "name": "Shade", "iconurl": "https://a/i.png", "level": 1, "maxlevel": 5, "xp": 100, "bMaxed": null,
            "nextlevelname": "Fury", "nextlevelxp": 200,
            "rgCards": [
                { "name": "1145360-Zagreus", "title": "Zagreus", "imgurl": "https://a/1.png", "arturl": "https://a/1.jpg", "markethash": "1145360-Zagreus", "owned": 2 },
                { "name": "1145360-Nyx", "title": "Nyx", "imgurl": "https://a/2.png", "arturl": "https://a/2.jpg", "markethash": "1145360-Nyx", "owned": "0" }
            ]
        }});
        let mut b = parse_badge(&v).unwrap();
        assert_eq!((b.level, b.max_level, b.xp, b.maxed, b.missing()), (1, 5, 100, false, 1));
        assert_eq!((b.name.as_str(), b.next_name.as_str(), b.next_xp), ("Shade", "Fury", 200));
        assert_eq!((b.cards[0].title.as_str(), b.cards[0].owned, b.cards[1].owned), ("Zagreus", 2, 0));
        b.maxed = true;
        assert_eq!(b.missing(), 0);
        // A game without cards.
        for none in [serde_json::json!({ "eresult": 1 }), serde_json::json!({ "badgedata": [] }), serde_json::json!({ "badgedata": { "rgCards": [] } })] {
            assert_eq!(parse_badge(&none), None, "{none}");
        }
    }

    #[test]
    fn an_answer_without_cards_leaves_the_badge() {
        for busy in [r#"{"eresult":84}"#, r#"{"eresult":2}"#, "<html>"] {
            assert!(read_badge(busy).is_err(), "{busy}");
        }
        let badge = GameBadge { level: 3, ..Default::default() };
        let mut state = State::default();
        state.apply(&page(APP, Part::Badge(Some(badge.clone()))));
        for body in [r#"{"success":false}"#, "null", "[]", r#"{"eresult":1}"#] {
            state.apply(&page(APP, Part::Badge(read_badge(body).unwrap())));
            assert_eq!(state.game_pages[&APP].badge, Some(badge.clone()), "{body}");
        }
    }

    #[test]
    fn dlc_you_own_come_first() {
        let owned = |id, added, store_assets| OwnedApp {
            app_id: id,
            name: format!("dlc {id}"),
            kind: "dlc".into(),
            parent: Some(APP),
            acquired_at: Some(added),
            store_assets,
            ..Default::default()
        };
        let store = |id, released| GameDlc { app_id: id, name: format!("store {id}"), picture: format!("https://a/{id}.jpg"), released, price: Some("5€".into()), ..Default::default() };
        let mut state = State::default();
        state.apply(&Event::Apps([owned(1, 50, true), owned(2, 90, true), owned(3, 99, false)].into_iter().collect()));
        assert_eq!(state.game_dlc(APP).len(), 2, "also before the store answers");
        state.apply(&page(APP, Part::Dlc(vec![store(4, 10), store(5, 20), store(1, 5), store(3, 1)])));
        let list = state.game_dlc(APP);
        assert_eq!(list.iter().map(|d| (d.app_id, d.owned)).collect::<Vec<_>>(), [(3, true), (2, true), (1, true), (5, false), (4, false)]);
        assert_eq!((list[2].picture.as_str(), list[2].added), ("https://a/1.jpg", Some(50)));
    }

    #[test]
    fn a_block_is_asked_again_when_it_is_old_or_failed() {
        let (asked, t) = (Asked::default(), Instant::now());
        let after = |secs| t + Duration::from_secs(secs);
        asked.failed(APP, Block::Achievements, t);
        assert!(asked.first(APP), "another page's failure");
        assert!(asked.due(APP, Block::Friends, t));
        assert!(!asked.first(APP) && asked.first(620));
        assert!(!asked.due(APP, Block::Friends, after(3599)));
        assert!(asked.due(APP, Block::Achievements, t) && !asked.due(APP, Block::Achievements, after(599)));
        assert!(asked.due(APP, Block::Achievements, after(600)));
        assert!(asked.due(APP, Block::Friends, after(3600)));
        // A failure is tried again sooner, but not at once.
        asked.failed(APP, Block::Friends, after(3601));
        assert!(!asked.due(APP, Block::Friends, after(3800)) && asked.due(APP, Block::Friends, after(3901)));
        // The game was played: everything of it is asked again.
        asked.due(620, Block::Friends, after(3901));
        asked.forget(APP);
        assert!(asked.due(APP, Block::Friends, after(3902)) && !asked.due(620, Block::Friends, after(3902)));
    }

    #[test]
    fn answers_survive_the_disk() {
        let activity = GameActivity {
            entries: vec![
                ActivityEntry { person: 1, time: 9, what: Activity::Achievements(vec![Achievement { name: "A".into(), ..Default::default() }]) },
                ActivityEntry { person: 2, time: 8, what: Activity::Screenshots(vec![FileEntry { id: 3, ..Default::default() }]) },
                ActivityEntry { person: 3, time: 7, what: Activity::FirstPlayed },
            ],
            older: Some(6),
        };
        let parts = [
            Part::Friends(Gameplay { owns: vec![PlayTime { steam_id: 4, recent: 5, total: 6 }], ..Default::default() }),
            Part::Badge(Some(GameBadge { cards: vec![GameCard::default()], ..Default::default() })),
            Part::Dlc(vec![GameDlc { app_id: 7, ..Default::default() }]),
            Part::Activity(activity),
        ];
        for part in parts {
            let back: Part = serde_json::from_str(&serde_json::to_string(&part).unwrap()).unwrap();
            assert_eq!(format!("{back:?}"), format!("{part:?}"));
        }
    }
}
