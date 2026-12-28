//! Native community pages, laid out like Steam's: a game's community hub
//! (screenshots, artwork, videos, news), Workshop item pages, guides,
//! discussions, Steam groups and achievements (yours, compared with a friend's).
//!
//! Data comes from `client::hub` (Steam's services, plus community pages
//! where there's no service). The same [`HubView`] draws them as pages in
//! the main window and inside windows of the Shift+Tab overlay, so nothing
//! here opens a browser except links to other websites.

mod achievements;
mod compose;
pub mod demo;
mod files;
mod forum;
pub mod group;
pub mod post;
pub mod rich;
#[path = "../../steam/hub.rs"]
mod steam;

pub use steam::{forum::topic_row, learn, seen, tabs, target};

use crate::steam::market;

use client::hub::{self, FileKind, FileQuery, Request};
use client::{Command, Event, State};
use egui::{Align, Align2, Color32, CornerRadius, Layout, Rect, Sense, Ui, vec2};
use extensions::{Action, Ctx, Extension, Manifest, PageSpec};
use i18n::t;
use model::{AppId, SteamId, art};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Mutex;
use ui::{Theme, icons, widgets as w};

/// Phosphor glyphs the shared icon list doesn't have yet.
pub const THUMBS_DOWN: &str = "\u{E48C}";
pub const FILM: &str = "\u{E792}";
pub const NEWSPAPER: &str = "\u{E344}";
pub const IMAGES: &str = "\u{E836}";

/// Tabs of a game's community hub, as on Steam.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum HubTab {
    #[default]
    All,
    Discussions,
    Screenshots,
    Artwork,
    Videos,
    Workshop,
    News,
    Guides,
    /// These two have a tab only in the Steam interface.
    Broadcasts,
    Reviews,
}

impl HubTab {
    const ALL: [HubTab; 8] = [HubTab::All, HubTab::Discussions, HubTab::Screenshots, HubTab::Artwork, HubTab::Videos, HubTab::Workshop, HubTab::News, HubTab::Guides];

    fn label(self) -> String {
        match self {
            HubTab::All => t!("All"),
            HubTab::Discussions => t!("Discussions"),
            HubTab::Screenshots => t!("Screenshots"),
            HubTab::Artwork => t!("Artwork"),
            HubTab::Videos => t!("Videos"),
            HubTab::Workshop => t!("Workshop"),
            HubTab::News => t!("News"),
            HubTab::Guides => t!("Guides"),
            HubTab::Broadcasts => t!("Broadcasts"),
            HubTab::Reviews => t!("Reviews"),
        }
        .to_string()
    }

    fn slug(self) -> &'static str {
        match self {
            HubTab::All => "all",
            HubTab::Discussions => "discussions",
            HubTab::Screenshots => "screenshots",
            HubTab::Artwork => "artwork",
            HubTab::Videos => "videos",
            HubTab::Workshop => "workshop",
            HubTab::News => "news",
            HubTab::Guides => "guides",
            HubTab::Broadcasts => "broadcasts",
            HubTab::Reviews => "reviews",
        }
    }

    fn from_slug(s: &str) -> HubTab {
        HubTab::ALL.into_iter().chain([HubTab::Broadcasts, HubTab::Reviews]).find(|t| t.slug() == s).unwrap_or_default()
    }
}

/// Parts of a Steam group. Its discussions are a [`View::Forum`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum GroupTab {
    #[default]
    Overview,
    Announcements,
    Events,
    Members,
    Comments,
}

impl GroupTab {
    const ALL: [(GroupTab, &str); 5] = [(GroupTab::Overview, ""), (GroupTab::Announcements, "announcements"), (GroupTab::Events, "events"), (GroupTab::Members, "members"), (GroupTab::Comments, "comments")];

    pub fn slug(self) -> &'static str {
        GroupTab::ALL.iter().find(|t| t.0 == self).map_or("", |t| t.1)
    }

    fn from_slug(s: &str) -> Option<GroupTab> {
        GroupTab::ALL.iter().find(|t| t.1 == s).map(|t| t.0)
    }
}

/// One page of community content.
#[derive(Debug, Clone, PartialEq)]
pub enum View {
    Hub { app: AppId, tab: HubTab },
    /// A Workshop item, screenshot, artwork or guide (guides show as guides).
    Item(u64),
    Guides(AppId),
    /// The forum of a game. Without a game it is one of Steam's own or of a
    /// group, and `forum` its whole path.
    Forum { app: AppId, forum: String },
    /// A Steam group, by its id or its name in addresses, in small letters.
    Group { key: String, tab: GroupTab },
    /// A discussion thread by its Steam link.
    Thread(String),
    Achievements { app: AppId, friend: Option<SteamId> },
    /// Screenshots, artwork, videos, Workshop items or guides someone shared,
    /// at first those of one game, or of all for 0.
    UserFiles { user: SteamId, kind: FileKind, app: AppId },
    /// Another page of the app (store, Workshop browser, profile).
    Page(String, Option<String>),
}

/// The pages this extension draws.
pub const PAGES: [&str; 8] = ["hub", "workshop_item", "guides", "discussions", "group", "thread", "achievements", "user_files"];

/// URL-ish names for kinds of shared files (page arguments).
pub fn kind_slug(k: FileKind) -> &'static str {
    match k {
        FileKind::Screenshots => "screenshots",
        FileKind::Art => "artwork",
        FileKind::Videos => "videos",
        FileKind::Guides => "guides",
        FileKind::Collections => "collections",
        FileKind::Items => "workshop",
    }
}

fn kind_from_slug(s: &str) -> FileKind {
    [FileKind::Screenshots, FileKind::Art, FileKind::Videos, FileKind::Guides, FileKind::Collections, FileKind::Items].into_iter().find(|k| kind_slug(*k) == s).unwrap_or(FileKind::Screenshots)
}

impl View {
    pub fn to_page(&self) -> (String, Option<String>) {
        let p = |s: &str| s.to_string();
        match self {
            View::Hub { app, tab: HubTab::All } => (p("hub"), Some(app.to_string())),
            View::Hub { app, tab } => (p("hub"), Some(format!("{app}/{}", tab.slug()))),
            View::Item(id) => (p("workshop_item"), Some(id.to_string())),
            View::Guides(app) => (p("guides"), Some(app.to_string())),
            View::Forum { app, forum } if forum.is_empty() => (p("discussions"), Some(app.to_string())),
            View::Forum { app, forum } => (p("discussions"), Some(format!("{app}/{forum}"))),
            View::Group { key, tab: GroupTab::Overview } => (p("group"), Some(key.clone())),
            View::Group { key, tab } => (p("group"), Some(format!("{key}/{}", tab.slug()))),
            View::Thread(url) => (p("thread"), Some(url.clone())),
            View::Achievements { app, friend: None } => (p("achievements"), Some(app.to_string())),
            View::Achievements { app, friend: Some(f) } => (p("achievements"), Some(format!("{app}/{f}"))),
            View::UserFiles { user, kind, app: 0 } => (p("user_files"), Some(format!("{user}/{}", kind_slug(*kind)))),
            View::UserFiles { user, kind, app } => (p("user_files"), Some(format!("{user}/{}/{app}", kind_slug(*kind)))),
            View::Page(page, arg) => (page.clone(), arg.clone()),
        }
    }

    pub fn from_page(page: &str, arg: Option<&str>) -> Option<View> {
        let arg = arg.unwrap_or_default();
        let (first, rest) = arg.split_once('/').unwrap_or((arg, ""));
        let app = first.parse::<AppId>().ok();
        Some(match page {
            "hub" => View::Hub { app: app?, tab: HubTab::from_slug(rest) },
            "workshop_item" | "guide" => View::Item(arg.parse().ok()?),
            "guides" => View::Guides(app?),
            "discussions" => View::Forum { app: app?, forum: rest.to_string() },
            "group" => View::Group { key: hub::group_path(first).map(|_| first.to_ascii_lowercase())?, tab: GroupTab::from_slug(rest)? },
            "thread" => View::Thread(arg.to_string()).filter_thread()?,
            "achievements" => View::Achievements { app: app?, friend: rest.parse().ok() },
            "user_files" => {
                let (kind, app) = rest.split_once('/').unwrap_or((rest, ""));
                View::UserFiles { user: first.parse().ok()?, kind: kind_from_slug(kind), app: app.parse().unwrap_or(0) }
            }
            _ => return None,
        })
    }

    fn filter_thread(self) -> Option<View> {
        match &self {
            View::Thread(u) if u.starts_with("https://steamcommunity.com/") => Some(self),
            _ => None,
        }
    }

    /// The game this page belongs to, if known without loading.
    fn app(&self) -> Option<AppId> {
        match self {
            View::Hub { app, .. } | View::Guides(app) | View::Forum { app, .. } | View::Achievements { app, .. } => Some(*app),
            View::Thread(url) => url.split("/app/").nth(1)?.split('/').next()?.parse().ok(),
            _ => None,
        }
    }

    /// The group this page belongs to.
    fn group(&self) -> Option<String> {
        let path = match self {
            View::Group { key, .. } => return Some(key.clone()),
            View::Forum { app: 0, forum } => forum.as_str(),
            View::Thread(url) => url.strip_prefix("https://steamcommunity.com/")?,
            _ => return None,
        };
        let mut parts = path.split('/');
        let (kind, key) = (parts.next()?, parts.next()?);
        (hub::group_path(key)? == format!("{kind}/{key}")).then(|| key.to_ascii_lowercase())
    }

    /// Short name for a back button or window title.
    pub fn title(&self, state: &State) -> String {
        let game = |a: &AppId| state.app_name(*a).unwrap_or_default().to_string();
        match self {
            View::Hub { app, tab: HubTab::All } => format!("{} · {}", game(app), t!("Community hub")),
            View::Hub { app, tab } => format!("{} · {}", game(app), tab.label()),
            View::Item(id) => match state.hub.items.get(id) {
                Some(Ok(i)) => i.entry.title.clone(),
                _ => t!("Workshop").to_string(),
            },
            View::Guides(app) => format!("{} · {}", game(app), t!("Guides")),
            View::Group { key, .. } => match state.hub.groups.get(key) {
                Some(Ok(g)) => g.name.clone(),
                _ => t!("Steam group").to_string(),
            },
            View::Forum { app: 0, .. } => t!("Discussions").to_string(),
            View::Forum { app, .. } => format!("{} · {}", game(app), t!("Discussions")),
            View::Thread(_) => t!("Discussions").to_string(),
            View::Achievements { app, .. } => format!("{} · {}", game(app), t!("Achievements")),
            View::UserFiles { user, kind, .. } => format!("{} · {}", state.persona(*user).name, files::kind_title(*kind)),
            View::Page(p, _) => p.clone(),
        }
    }
}

/// Where a Steam link goes in the app. `None` = not a page we draw (it then
/// opens in the browser).
pub fn route(url: &str) -> Option<View> {
    let url = rich::unwrap_link(url);
    crate::links::steam_pages().then(|| route_in_steam(&url)).flatten().or_else(|| route_in_all(&url))
}

/// Where a link in a text of the community goes in the app: one of these pages,
/// or any other that Aurora has.
pub fn view_of(url: &str) -> Option<View> {
    route(url).or_else(|| crate::links::in_app(&rich::unwrap_link(url)).map(|(page, arg)| View::Page(page, arg)))
}

/// Pages that only the Steam interface has: the Market, the front of the
/// Workshop and its lists, the discussions, two more tabs of a hub.
fn route_in_steam(url: &str) -> Option<View> {
    let url = crate::links::validate_http_url(url)?;
    if url.host_str().is_none_or(|h| h.trim_start_matches("www.") != "steamcommunity.com") {
        return None;
    }
    let path: Vec<&str> = url.path_segments()?.filter(|p| !p.is_empty()).collect();
    let page = |page: &str, arg: Option<String>| Some(View::Page(page.into(), arg));
    match path[..] {
        ["market", ref rest @ ..] => page(market::PAGE, Some(market::arg_of_url(rest, url.query().unwrap_or_default())?)),
        ["workshop"] => page("workshop", None),
        ["workshop", "about"] => page("workshop", Some(format!("{}/about", url.query_pairs().find(|p| p.0 == "appid")?.1.parse::<AppId>().ok()?))),
        ["workshop", "browse", ..] => page("workshop", Some(crate::builtin::workshop::arg_of_query(url.query_pairs())?)),
        ["discussions"] => page(crate::builtin::community_home::PAGE, Some("discussions".into())),
        ["app", id, tab @ ("reviews" | "broadcasts"), ..] => Some(View::Hub { app: id.parse().ok()?, tab: HubTab::from_slug(tab) }),
        _ => None,
    }
}

fn route_in_all(url: &str) -> Option<View> {
    let lower = url.to_ascii_lowercase();
    let rest = lower.strip_prefix("https://").or_else(|| lower.strip_prefix("http://"))?;
    let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
    let (path, mark) = path.split_once('#').unwrap_or((path, ""));
    let (path, query) = path.split_once('?').unwrap_or((path, ""));
    let param = |k: &str| query.split('&').find_map(|kv| kv.strip_prefix(&format!("{k}="))).map(str::to_string);
    let parts: Vec<&str> = path.split('/').filter(|p| !p.is_empty()).collect();
    let num = |s: Option<&&str>| s.and_then(|s| s.parse::<u64>().ok());
    match host {
        "steamcommunity.com" => match parts.as_slice() {
            ["sharedfiles" | "workshop", "filedetails", ..] => Some(View::Item(param("id")?.parse().ok()?)),
            ["workshop", "browse", ..] => Some(View::Page("workshop".into(), Some(param("appid")?))),
            ["app", id, more @ ..] => {
                let app = id.parse().ok()?;
                Some(match more {
                    [] => View::Hub { app, tab: HubTab::All },
                    ["guides", ..] => View::Guides(app),
                    ["screenshots", ..] => View::Hub { app, tab: HubTab::Screenshots },
                    ["images", ..] => View::Hub { app, tab: HubTab::Artwork },
                    ["videos", ..] => View::Hub { app, tab: HubTab::Videos },
                    ["allnews" | "news", ..] => View::Hub { app, tab: HubTab::News },
                    ["workshop", ..] => View::Page("workshop".into(), Some(app.to_string())),
                    ["achievements", ..] => View::Achievements { app, friend: None },
                    [forum @ ("discussions" | "tradingforum" | "eventcomments"), tail @ ..] => {
                        // /discussions/<n>/<topic>/ is a thread; /discussions/<n>/ a forum.
                        let (sub, topic) = match (forum, tail) {
                            (&"discussions", [n, topic, ..]) => (format!("discussions/{n}/"), Some(*topic)),
                            (&"discussions", [n]) => (format!("discussions/{n}/"), None),
                            (&"discussions", []) => (String::new(), None),
                            (f, [topic, ..]) => (format!("{f}/"), Some(*topic)),
                            (f, []) => (format!("{f}/"), None),
                        };
                        match topic.filter(|t| t.chars().all(|c| c.is_ascii_digit())) {
                            Some(topic) => {
                                View::Thread(format!("https://steamcommunity.com/app/{app}/{sub}{topic}/"))
                            }
                            None => View::Forum { app, forum: sub },
                        }
                    }
                    _ => View::Hub { app, tab: HubTab::All },
                })
            }
            // Steam's own forums belong to no game.
            ["discussions", "forum", n, topic, ..] if topic.chars().all(|c| c.is_ascii_digit()) => Some(View::Thread(format!("https://steamcommunity.com/discussions/forum/{}/{topic}/", n.parse::<u32>().ok()?))),
            ["discussions", "forum", n, ..] => Some(View::Forum { app: 0, forum: format!("discussions/forum/{}/", n.parse::<u32>().ok()?) }),
            [kind @ ("groups" | "gid"), key, more @ ..] => {
                // Not a name that reads as an id, and not a part of an id.
                hub::group_path(key).filter(|path| path.starts_with(kind))?;
                let key = key.to_string();
                match more {
                    [] => Some(View::Group { key, tab: GroupTab::from_slug(mark.split('/').next().unwrap_or(mark)).unwrap_or_default() }),
                    [tab @ ("announcements" | "events" | "members" | "comments")] => Some(View::Group { key, tab: GroupTab::from_slug(tab)? }),
                    [forum @ ("discussions" | "eventcomments"), tail @ ..] => {
                        let number = |s: &&str| s.bytes().all(|b| b.is_ascii_digit());
                        let path = |sub: String| format!("{kind}/{key}/{forum}/{sub}");
                        match (*forum, tail) {
                            (_, []) => Some(View::Forum { app: 0, forum: path(String::new()) }),
                            ("discussions", [n]) if number(n) => Some(View::Forum { app: 0, forum: path(format!("{n}/")) }),
                            ("discussions", [n, topic, ..]) if number(n) && number(topic) => Some(View::Thread(format!("https://steamcommunity.com/{}", path(format!("{n}/{topic}/"))))),
                            ("eventcomments", [topic, ..]) if number(topic) => Some(View::Thread(format!("https://steamcommunity.com/{}", path(format!("{topic}/"))))),
                            _ => None,
                        }
                    }
                    _ => None,
                }
            }
            ["stats", id, ..] => Some(View::Achievements { app: id.parse().ok()?, friend: None }),
            ["profiles", id, "stats", app, ..] => Some(View::Achievements { app: app.parse().ok()?, friend: id.parse().ok() }),
            ["profiles", id, what @ ("screenshots" | "images" | "videos" | "myworkshopfiles"), ..] => {
                let kind = match *what {
                    "images" => FileKind::Art,
                    "videos" => FileKind::Videos,
                    "myworkshopfiles" => match param("section").as_deref() {
                        Some("guides") => FileKind::Guides,
                        Some("collections") => FileKind::Collections,
                        _ => FileKind::Items,
                    },
                    _ => FileKind::Screenshots,
                };
                Some(View::UserFiles { user: num(Some(id))?, kind, app: param("appid").and_then(|a| a.parse().ok()).unwrap_or(0) })
            }
            ["profiles", id, "inventory", ..] => Some(View::Page("inventory".into(), Some(num(Some(id))?.to_string()))),
            ["profiles", id] => Some(View::Page("profile".into(), Some(num(Some(id))?.to_string()))),
            _ => None,
        },
        "store.steampowered.com" => match parts.as_slice() {
            ["app", id, ..] => Some(View::Page("store".into(), Some(format!("app:{}", id.parse::<AppId>().ok()?)))),
            _ => None,
        },
        _ => None,
    }
}

/// Whether the account subscribes to a Workshop item, once Steam has said so
/// or it was changed here.
pub fn subscribed(state: &State, id: u64) -> Option<bool> {
    state.hub.marks.get(&id)?.subscribed
}

/// The question what the account has to do with items of a Workshop: for those
/// that nothing is known of, and again after a minute without an answer.
pub fn want_marks(state: &State, app_id: AppId, ids: impl Iterator<Item = u64>) -> Option<Command> {
    static ASKED: Mutex<Option<(SteamId, HashMap<u64, std::time::Instant>)>> = Mutex::new(None);
    if state.steam_id == 0 {
        return None;
    }
    let mut asked = ASKED.lock().unwrap();
    if asked.as_ref().is_none_or(|a| a.0 != state.steam_id) {
        *asked = Some((state.steam_id, HashMap::new()));
    }
    let asked = &mut asked.as_mut()?.1;
    let now = std::time::Instant::now();
    let old = |at: &std::time::Instant| now.duration_since(*at) >= std::time::Duration::from_secs(60);
    let file_ids: Vec<u64> = ids.filter(|id| subscribed(state, *id).is_none() && asked.get(id).is_none_or(old)).collect();
    asked.extend(file_ids.iter().map(|id| (*id, now)));
    (!file_ids.is_empty()).then_some(Command::Hub(Request::Marks { app_id, file_ids }))
}

/// What a view needs from the app while it draws; commands, actions and
/// pages to open are collected and handed over afterwards.
pub struct Io<'a> {
    pub state: &'a State,
    pub local: &'a local::LocalState,
    pub cmds: Vec<Command>,
    pub actions: Vec<Action>,
    pub open: Vec<View>,
    /// Drawn inside an overlay window (narrower, no app navigation).
    pub overlay: bool,
}

impl<'a> Io<'a> {
    pub fn new(state: &'a State, local: &'a local::LocalState, overlay: bool) -> Self {
        Self { state, local, cmds: Vec::new(), actions: Vec::new(), open: Vec::new(), overlay }
    }
    fn send(&mut self, c: Command) {
        self.cmds.push(c);
    }
    fn go(&mut self, v: View) {
        self.open.push(v);
    }
    /// Ask for one of Steam's web pages, once.
    fn ask_page(&mut self, req: client::web_pages::Request) {
        if page_wanted(&req) {
            self.send(Command::WebPage(req));
        }
    }
    fn lang(&self) -> String {
        i18n::language().steam_name().to_string()
    }
}

/// Whether a web page is to be asked for now: once, then again after a while.
pub fn page_wanted(req: &client::web_pages::Request) -> bool {
    static ASKED: Mutex<Vec<(String, std::time::Instant)>> = Mutex::new(Vec::new());
    let mut asked = ASKED.lock().unwrap();
    asked.retain(|(_, at)| at.elapsed() < std::time::Duration::from_secs(30));
    let key = req.key();
    let new = asked.iter().all(|a| a.0 != key);
    if new {
        asked.push((key, std::time::Instant::now()));
    }
    new
}

/// Filters and paging of a list (guides, screenshots…).
#[derive(Debug, Clone)]
struct ListState {
    sort: u32,
    days: u32,
    search: String,
    submitted: String,
    page: u32,
    tags: BTreeSet<String>,
    my_language: bool,
}

impl Default for ListState {
    fn default() -> Self {
        Self { sort: 3, days: 7, search: String::new(), submitted: String::new(), page: 1, tags: BTreeSet::new(), my_language: false }
    }
}

/// Draws community views and remembers their per-page state. The main
/// window has one; the overlay has its own with a back button.
#[derive(Default)]
pub struct HubView {
    /// Open views; the last one shows.
    pub stack: Vec<View>,
    asked: HashMap<String, std::time::Instant>,
    lists: HashMap<(AppId, HubTab), ListState>,
    /// Page shown per forum / thread.
    pages: HashMap<String, u32>,
    /// Which picture of an item is large.
    media: HashMap<u64, usize>,
    /// Mature items the user chose to see.
    mature_ok: HashSet<u64>,
    lightbox: Option<String>,
    /// Open news post.
    news_open: Option<String>,
    /// The news that is read in the Steam interface. It stays when the list it
    /// came from is forgotten.
    article: Option<client::feed::Post>,
    /// The cards of the tab that is open there.
    wall: steam::wall::Wall,
    /// Section to scroll to in a guide.
    scroll_to: Option<usize>,
    ach_filter: u8,
    ach_sort: u8,
    show_all_notes: bool,
    /// Game, show and sort picked on someone's files page.
    user_filters: HashMap<(SteamId, FileKind, AppId), hub::UserFilter>,
    /// The search in that page's game menu.
    user_game_search: String,
    /// What is written in the search field of a forum or of a thread.
    topic_search: String,
    /// What is being written, by where it goes: the address of a thread, the
    /// key of a forum without its page, [`hub::comments_key`].
    drafts: HashMap<String, compose::Draft>,
    groups: group::Lists,
}

impl HubView {
    pub fn current(&self) -> Option<&View> {
        self.stack.last()
    }

    /// Show a view (replacing the history when `reset`).
    pub fn open(&mut self, v: View, reset: bool) {
        if reset {
            self.stack.clear();
        }
        if self.stack.last() != Some(&v) {
            self.stack.push(v);
        }
        self.scroll_to = None;
        self.article = None;
        // A question that nobody answered does not come back later.
        self.groups.leave = None;
    }

    /// What was typed, asked and picked belongs to the account that is gone.
    pub fn forget_account(&mut self) {
        *self = Self { stack: std::mem::take(&mut self.stack), ..Self::default() };
    }

    /// Send a request once (until `retry`).
    fn ask(&mut self, io: &mut Io, key: String, have: bool, req: impl FnOnce() -> Request) {
        if self.should_request(key, have) {
            io.send(Command::Hub(req()));
        }
    }

    fn should_request(&mut self, key: String, have: bool) -> bool {
        let retry = std::time::Duration::from_secs(15);
        if have {
            self.asked.remove(&key);
            return false;
        }
        if self.asked.get(&key).is_some_and(|sent| sent.elapsed() < retry) {
            return false;
        }
        self.asked.retain(|_, at| at.elapsed() < retry);
        self.asked.insert(key, std::time::Instant::now());
        true
    }

    fn retry(&mut self, io: &mut Io, req: Request) {
        io.send(Command::Hub(req));
    }

    /// Open a link from content: our own page when we have one, the
    /// picture viewer for pictures, the browser for other websites.
    fn follow(&mut self, io: &mut Io, click: rich::Click) {
        match click {
            rich::Click::Image(img) => {
                if crate::links::validate_http_url(&img).is_some() {
                    self.lightbox = Some(img);
                }
            }
            rich::Click::Link(url) => {
                if let Some(v) = view_of(&url) {
                    io.go(v);
                } else {
                    crate::links::open_http(&url);
                }
            }
        }
    }

    /// Draw the current view, filling `ui`.
    pub fn show(&mut self, ui: &mut Ui, t: &Theme, io: &mut Io) {
        let Some(view) = self.stack.last().cloned() else {
            w::empty(ui, t, icons::USERS, t!("Community"), t!("Open a game's community hub from its library page."));
            return;
        };
        if io.overlay && self.stack.len() > 1 {
            let back = self.stack[self.stack.len() - 2].title(io.state);
            ui.horizontal(|ui| {
                if w::button(ui, t, Some(icons::BACK), &back, w::Kind::Ghost, w::Size::Sm).clicked() {
                    self.stack.pop();
                }
            });
            ui.add_space(2.0);
        }
        // A news has a place of its own, and the list behind it keeps its own.
        let salt = format!("hub-scroll-{view:?}{}", self.article.as_ref().map_or("", |a| &a.url));
        w::page_scroll(ui, egui::ScrollArea::vertical().id_salt(salt).auto_shrink([false, false])).show(ui, |ui| {
            let pad = if io.overlay { 4.0 } else { 24.0 };
            let wide = if ui::steam(t) && !io.overlay { steam::WIDE } else { 1240.0 };
            let top = ui.cursor().top();
            if ui::steam(t) && !io.overlay && steam::show(self, ui, t, io, &view) {
                return crate::steam::web_style::end(ui, top, 30.0);
            }
            match &view {
                View::Hub { app, tab } => {
                    self.hub_header(ui, t, io, *app, *tab);
                    w::centered(ui, wide, pad, |ui| files::hub_tab(self, ui, t, io, *app, *tab));
                }
                View::Guides(app) => {
                    self.hub_header(ui, t, io, *app, HubTab::Guides);
                    w::centered(ui, wide, pad, |ui| files::guides(self, ui, t, io, *app));
                }
                View::Item(id) => w::centered(ui, wide, pad, |ui| files::item(self, ui, t, io, *id)),
                View::Forum { app, forum } => {
                    if *app != 0 {
                        self.hub_header(ui, t, io, *app, HubTab::Discussions);
                    }
                    w::centered(ui, wide, pad, |ui| forum::forum(self, ui, t, io, *app, forum));
                }
                View::Thread(url) => {
                    if let Some(app) = view.app() {
                        self.hub_header(ui, t, io, app, HubTab::Discussions);
                    }
                    w::centered(ui, wide, pad, |ui| forum::thread(self, ui, t, io, url));
                }
                View::Group { key, tab } => w::centered(ui, 1100.0, pad, |ui| group::show(self, ui, t, io, key, *tab)),
                View::Achievements { app, friend } => w::centered(ui, 1100.0, pad, |ui| achievements::show(self, ui, t, io, *app, *friend)),
                View::UserFiles { user, kind, app } => w::centered(ui, wide, pad, |ui| files::user_files(self, ui, t, io, *user, *kind, *app)),
                View::Page(..) => {}
            }
            if ui::steam(t) && !io.overlay {
                crate::steam::web_style::end(ui, top, 30.0);
            } else {
                ui.add_space(30.0);
            }
        });
        self.show_lightbox(ui, t);
    }

    /// A picture shown large over the page.
    fn show_lightbox(&mut self, ui: &mut Ui, t: &Theme) {
        let Some(url) = self.lightbox.clone() else { return };
        if crate::links::validate_http_url(&url).is_none() {
            self.lightbox = None;
            return;
        }
        let screen = ui.max_rect().expand(8.0);
        let mut close = false;
        egui::Area::new(egui::Id::unique(("hub-lightbox", ui.scope_id()))).order(egui::Order::Foreground).fixed_pos(screen.min).show(ui.ctx(), |ui| {
            let (r, resp) = ui.allocate_exact_size(screen.size(), Sense::click());
            ui.painter().rect_filled(r, CornerRadius::ZERO, Color32::from_black_alpha(225));
            let inner = r.shrink(28.0);
            if !w::paint_contain(ui, inner, &url, Align2::CENTER_CENTER) {
                ui.put(Rect::from_center_size(r.center(), vec2(40.0, 40.0)), egui::Spinner::new().size(32.0).color(t.accent));
            }
            let x = Rect::from_min_size(egui::pos2(r.right() - 48.0, r.top() + 12.0), vec2(36.0, 36.0));
            ui.painter().text(x.center(), Align2::CENTER_CENTER, icons::X, w::font(22.0), Color32::WHITE);
            close = resp.clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape));
        });
        if close {
            self.lightbox = None;
        }
    }

    /// The hub's banner and tab row, shared by the hub, guides and discussions.
    fn hub_header(&mut self, ui: &mut Ui, t: &Theme, io: &mut Io, app: AppId, active: HubTab) {
        if ui::steam(t) && !io.overlay {
            return steam::header(ui, io, app, active);
        }
        let name = io.state.app_name(app).map(String::from).unwrap_or_default();
        let full = ui.available_width();
        let h = if io.overlay { 92.0 } else { 150.0 };
        let (banner, _) = ui.allocate_exact_size(vec2(full, h), Sense::hover());
        if !w::paint_cover(ui, banner, &art::hero(app), CornerRadius::ZERO) {
            w::gradient(ui.painter(), banner, t.accent.gamma_multiply(0.3), t.accent_2.gamma_multiply(0.2), true);
        }
        w::fade_down(ui, banner, t.bg, 0.0);
        let pad = if io.overlay { 12.0 } else { 32.0 };
        let cap_h = if io.overlay { 44.0 } else { 62.0 };
        let cap = Rect::from_min_size(egui::pos2(banner.left() + pad, banner.bottom() - cap_h - 12.0), vec2(cap_h * 460.0 / 215.0, cap_h));
        w::image_or_title(ui, t, cap, &art::header(app), &name, CornerRadius::same(4));
        let x = cap.right() + 14.0;
        ui.painter().text(egui::pos2(x, cap.top() + 4.0), Align2::LEFT_TOP, &name, w::font_bold(if io.overlay { 18.0 } else { 26.0 }), Color32::WHITE);
        ui.painter().text(egui::pos2(x, cap.bottom()), Align2::LEFT_BOTTOM, t!("Community hub"), w::font_medium(13.0), t.text_dim);
        // Store page and Workshop on the right, like Steam's hub header.
        let right = Rect::from_min_max(egui::pos2(banner.right() - 360.0, cap.top()), egui::pos2(banner.right() - pad, cap.bottom()));
        let mut r = ui.new_child(egui::UiBuilder::new().max_rect(right).layout(Layout::right_to_left(Align::Center)));
        if w::button(&mut r, t, Some(icons::STOREFRONT), t!("Store page"), w::Kind::Secondary, w::Size::Sm).clicked() {
            io.go(View::Page("store".into(), Some(format!("app:{app}"))));
        }
        ui.add_space(6.0);
        // Tabs.
        let side = if io.overlay { 4.0 } else { 24.0 };
        w::centered(ui, 1240.0, side, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(2.0, 4.0);
                for tab in HubTab::ALL {
                    if w::nav_tab(ui, t, &tab.label(), tab == active, 34.0).clicked() && tab != active {
                        io.go(match tab {
                            HubTab::Discussions => View::Forum { app, forum: String::new() },
                            HubTab::Guides => View::Guides(app),
                            HubTab::Workshop => View::Page("workshop".into(), Some(app.to_string())),
                            tab => View::Hub { app, tab },
                        });
                    }
                }
            });
            let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
            ui.painter().rect_filled(line, CornerRadius::ZERO, t.border);
        });
        ui.add_space(12.0);
    }
}

/// Two columns side by side when there's room (main + sidebar), stacked otherwise.
fn columns<'a>(ui: &mut Ui, side: f32, hv: &mut HubView, io: &mut Io<'a>, main: impl FnOnce(&mut Ui, &mut HubView, &mut Io<'a>), right: impl FnOnce(&mut Ui, &mut HubView, &mut Io<'a>)) {
    let total = ui.available_width();
    if total > 820.0 {
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 24.0;
            ui.vertical(|ui| {
                ui.set_width(total - side - 24.0);
                main(ui, hv, io);
            });
            ui.vertical(|ui| {
                ui.set_width(side);
                right(ui, hv, io);
            });
        });
    } else {
        main(ui, hv, io);
        ui.add_space(16.0);
        right(ui, hv, io);
    }
}

/// Paging row: Previous · Page x of y · Next. Returns the new page.
fn pager(ui: &mut Ui, t: &Theme, page: u32, pages: u32) -> Option<u32> {
    let mut to = None;
    if pages <= 1 {
        return None;
    }
    ui.horizontal(|ui| {
        ui.add_enabled_ui(page > 1, |ui| {
            if w::button(ui, t, Some(icons::CARET_LEFT), t!("Previous"), w::Kind::Secondary, w::Size::Sm).clicked() {
                to = Some(page - 1);
            }
        });
        ui.label(w::text(t!("Page {page} of {pages}", page = page, pages = pages), 13.0, t.text_dim));
        ui.add_enabled_ui(page < pages, |ui| {
            if w::button(ui, t, Some(icons::CARET_RIGHT), t!("Next"), w::Kind::Secondary, w::Size::Sm).clicked() {
                to = Some(page + 1);
            }
        });
    });
    to
}

/// Steam's 0–5 stars, or "Not enough ratings".
fn stars(ui: &mut Ui, t: &Theme, up: u32, down: u32, size: f32) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 1.0;
        match hub::stars(up, down) {
            Some(n) => {
                for i in 0..5 {
                    ui.label(w::text(icons::STAR, size, if i < n { t.away } else { t.border }));
                }
            }
            None => {
                ui.label(w::text(t!("Not enough ratings"), size - 1.0, t.text_faint));
            }
        }
    });
}

/// An error box with "Try again".
fn error(ui: &mut Ui, t: &Theme, msg: &str) -> bool {
    let mut again = false;
    ui.vertical_centered(|ui| {
        ui.add_space(40.0);
        ui.label(w::text(icons::WARNING, 34.0, t.text_faint));
        ui.add_space(6.0);
        ui.label(w::text(i18n::tr_dyn(msg), 14.0, t.text_dim));
        ui.add_space(8.0);
        again = w::button(ui, t, Some(icons::REFRESH), t!("Try again"), w::Kind::Secondary, w::Size::Sm).clicked();
    });
    again
}

/// Avatar and name of a Steam user (name from the persona once known).
fn author(ui: &mut Ui, t: &Theme, io: &mut Io, id: SteamId, fallback: &str, size: f32) {
    let p = io.state.persona(id);
    let name = if p.name.is_empty() { fallback.to_string() } else { p.name.clone() };
    let r = ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        w::avatar(ui, t, &art::avatar(p.avatar_hash.as_deref()), size, None);
        ui.label(w::text_semibold(if name.is_empty() { "…".to_string() } else { name }, (size * 0.5).clamp(11.5, 14.0), t.text));
    });
    if id != 0 && r.response.interact(Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(t!("View profile")).clicked() {
        io.go(View::Page("profile".into(), Some(id.to_string())));
    }
}

/// The extension that owns the community pages in the main window.
#[derive(Default)]
pub struct Hub {
    view: HubView,
    /// Whose pages these are.
    account: SteamId,
}

impl Extension for Hub {
    fn manifest(&self) -> Manifest {
        Manifest { id: "community_hub", name: "Community hub", author: "Aurora", description: "Workshop items, guides, discussions and achievements", core: true, ..Manifest::DEFAULT }
    }

    fn pages(&self) -> Vec<PageSpec> {
        PAGES.iter().map(|p| PageSpec::new(*p, *p, icons::USERS).hidden().order(960)).collect()
    }

    fn on_navigate(&mut self, page: &str, arg: Option<&str>) {
        if let Some(v) = View::from_page(page, arg) {
            self.view.open(v, true);
        }
    }

    fn on_event(&mut self, event: &Event, ctx: &mut Ctx) {
        let account = match event {
            Event::LoggedOut { .. } | Event::LoginFailed(_) => 0,
            Event::LoggedIn { steam_id, .. } => *steam_id,
            _ => self.account,
        };
        if account != self.account {
            self.account = account;
            self.view.forget_account();
        }
        match event {
            Event::WorkshopChangeDone { on, off, failed, why } => {
                let count = |n: &usize| crate::steam::web_style::count(*n as u64);
                match (on, off) {
                    (0, 0) => {}
                    (1, 0) => ctx.toast(t!("Subscribed. Downloading it if the game is installed…")),
                    (0, 1) => ctx.toast(t!("Unsubscribed. Steam will remove it from the game.")),
                    (on, 0) => ctx.toast(t!("Subscribed to {n} items", n = count(on))),
                    (0, off) => ctx.toast(t!("Unsubscribed from {n} items", n = count(off))),
                    (on, off) => ctx.toast(t!("Subscribed to {n} items, unsubscribed from {m}", n = count(on), m = count(off))),
                }
                if *failed > 0 {
                    ctx.toast(t!("{n} items could not be changed: {error}", n = count(failed), error = why));
                }
            }
            Event::Hub(hub::Response::GroupChanged { result: Err(e), .. }) => ctx.toast(i18n::tr_dyn(e)),
            Event::Hub(hub::Response::Voted { result: Err(e), .. }) => ctx.toast(t!("Couldn't save your rating: {error}", error = e)),
            Event::Hub(hub::Response::Favorited { add, result, .. }) => ctx.toast(match (result, add) {
                (Ok(()), true) => t!("Added to your favorites").to_string(),
                (Ok(()), false) => t!("Removed from your favorites").to_string(),
                (Err(e), _) => t!("Couldn't change favorites: {error}", error = e),
            }),
            _ => {}
        }
    }

    fn page(&mut self, _page: &str, ui: &mut Ui, ctx: &mut Ctx) {
        let t = ctx.theme.clone();
        let (cmds, actions, open) = {
            let mut io = Io::new(ctx.state, ctx.local, false);
            self.view.show(ui, &t, &mut io);
            (io.cmds, io.actions, io.open)
        };
        for c in cmds {
            ctx.send(c);
        }
        for a in actions {
            ctx.act(a);
        }
        for v in open {
            let (page, arg) = v.to_page();
            ctx.navigate(&page, arg);
        }
    }
}

/// Requests for the `Files` list of a hub tab.
fn file_query(app: AppId, kind: FileKind, l: &ListState, per_page: u32, page: u32, lang: String) -> FileQuery {
    let mut tags: Vec<String> = l.tags.iter().cloned().collect();
    if l.my_language && kind == FileKind::Guides {
        let mut name = i18n::language().steam_name().to_string();
        name[..1].make_ascii_uppercase();
        tags.push(name);
    }
    FileQuery {
        app_id: app,
        kind,
        sort: l.sort,
        days: if l.sort == 3 { l.days } else { 0 },
        page,
        per_page,
        search: l.submitted.clone(),
        tags,
        language: lang,
        mature: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn routes_steam_links() {
        // As in the other themes.
        let _one = crate::links::WINDOW_IN_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        crate::links::use_steam_pages(false);
        assert_eq!(route("https://steamcommunity.com/sharedfiles/filedetails/?id=123456&searchtext="), Some(View::Item(123456)));
        assert_eq!(route("https://steamcommunity.com/workshop/filedetails/?id=9"), Some(View::Item(9)));
        assert_eq!(route("https://steamcommunity.com/app/413150/guides/"), Some(View::Guides(413150)));
        assert_eq!(route("https://steamcommunity.com/app/413150"), Some(View::Hub { app: 413150, tab: HubTab::All }));
        assert_eq!(route("https://steamcommunity.com/app/413150/screenshots/?p=1"), Some(View::Hub { app: 413150, tab: HubTab::Screenshots }));
        assert_eq!(route("https://steamcommunity.com/app/413150/discussions/"), Some(View::Forum { app: 413150, forum: String::new() }));
        assert_eq!(route("https://steamcommunity.com/app/413150/discussions/1/"), Some(View::Forum { app: 413150, forum: "discussions/1/".into() }));
        assert_eq!(
            route("https://steamcommunity.com/app/413150/discussions/0/564798618066955213/?ctp=2#c1"),
            Some(View::Thread("https://steamcommunity.com/app/413150/discussions/0/564798618066955213/".into()))
        );
        assert_eq!(route("https://steamcommunity.com/app/413150/tradingforum/"), Some(View::Forum { app: 413150, forum: "tradingforum/".into() }));
        assert_eq!(route("https://steamcommunity.com/discussions/forum/1/"), Some(View::Forum { app: 0, forum: "discussions/forum/1/".into() }));
        assert_eq!(route("https://steamcommunity.com/discussions/forum/1/415/?ctp=2"), Some(View::Thread("https://steamcommunity.com/discussions/forum/1/415/".into())));
        assert_eq!(route("https://steamcommunity.com/app/440/workshop/"), Some(View::Page("workshop".into(), Some("440".into()))));
        assert_eq!(route("https://store.steampowered.com/app/620/Portal_2/"), Some(View::Page("store".into(), Some("app:620".into()))));
        assert_eq!(route("https://steamcommunity.com/profiles/76561197960265729"), Some(View::Page("profile".into(), Some("76561197960265729".into()))));
        assert_eq!(route("https://steamcommunity.com/profiles/76561197960265729/screenshots/"), Some(View::UserFiles { user: 76561197960265729, kind: FileKind::Screenshots, app: 0 }));
        assert_eq!(route("https://steamcommunity.com/profiles/76561197960265729/myworkshopfiles/?section=guides"), Some(View::UserFiles { user: 76561197960265729, kind: FileKind::Guides, app: 0 }));
        assert_eq!(route("https://steamcommunity.com/profiles/76561197960265729/myworkshopfiles/?section=collections&appid=620"), Some(View::UserFiles { user: 76561197960265729, kind: FileKind::Collections, app: 620 }));
        assert_eq!(route("https://steamcommunity.com/linkfilter/?u=https%3A%2F%2Fstardewvalleywiki.com"), None);
        let group = |tab| Some(View::Group { key: "nightowls".into(), tab });
        assert_eq!(route("https://steamcommunity.com/groups/NightOwls"), group(GroupTab::Overview));
        assert_eq!(route("http://steamcommunity.com/groups/nightowls#announcements"), group(GroupTab::Announcements));
        assert_eq!(route("https://steamcommunity.com/groups/nightowls/members?p=2"), group(GroupTab::Members));
        assert_eq!(route("https://steamcommunity.com/gid/103582791429521412"), Some(View::Group { key: "103582791429521412".into(), tab: GroupTab::Overview }));
        assert_eq!(route("https://steamcommunity.com/groups/nightowls/discussions/3/"), Some(View::Forum { app: 0, forum: "groups/nightowls/discussions/3/".into() }));
        for topic in ["discussions/3/42/", "eventcomments/42/"] {
            let thread = View::Thread(format!("https://steamcommunity.com/groups/nightowls/{topic}"));
            assert_eq!(thread.group().as_deref(), Some("nightowls"));
            assert_eq!(route(&format!("https://steamcommunity.com/groups/NightOwls/{topic}?ctp=2#c5")), Some(thread));
        }
        // A name of digits only is a name, in every address of the group.
        let numbered = View::Group { key: "1337".into(), tab: GroupTab::Overview };
        assert_eq!(route("https://steamcommunity.com/groups/1337"), Some(numbered.clone()));
        assert_eq!(numbered.group().and_then(|key| hub::group_path(&key)).as_deref(), Some("groups/1337"));
        for path in ["groups/1337/discussions/0/42/", "groups/1337/eventcomments/42/"] {
            assert_eq!(View::Thread(format!("https://steamcommunity.com/{path}")).group().as_deref(), Some("1337"));
        }
        // The page of the id would be that of another group.
        for path in ["groups/103582791429521412/discussions/", "gid/1337/discussions/", "app/620/discussions/", "discussions/forum/1/"] {
            assert_eq!(View::Forum { app: 0, forum: path.into() }.group(), None, "{path}");
        }
        // Without a page here: a curator, a single announcement or event, a name that looks like an id.
        for other in ["nightowls/curation", "nightowls/events/7", "nightowls/announcements/detail/501", "103582791429521412", "../market", "nightowls/discussions/search/"] {
            assert_eq!(route(&format!("https://steamcommunity.com/groups/{other}")), None, "{other}");
        }
        assert_eq!(route("https://steamcommunity.com/gid/1337"), None);
        assert_eq!(route("https://stardewvalleywiki.com/Tools"), None);
        assert_eq!(route("https://store.steampowered.com/checkout/"), None);
    }

    #[test]
    fn the_steam_interface_has_pages_of_its_own_for_more_links() {
        let page = |page: &str, arg: Option<&str>| Some(View::Page(page.into(), arg.map(String::from)));
        for (url, view) in [
            ("https://steamcommunity.com/market/", page("market", Some(""))),
            ("https://steamcommunity.com/market/search?appid=730&q=Red+Line", page("market", Some("search/730/Red Line"))),
            ("https://steamcommunity.com/market/listings/440/Mann%20Co.%20Key", page("market", Some("item/440/Mann Co. Key"))),
            ("https://steamcommunity.com/market/faq/", None),
            ("https://steamcommunity.com/workshop/", page("workshop", None)),
            ("https://steamcommunity.com/workshop/browse/?appid=620&section=collections", page("workshop", Some("620/collections"))),
            ("https://steamcommunity.com/workshop/about/?appid=620", page("workshop", Some("620/about"))),
            ("https://steamcommunity.com/discussions/", page("community_home", Some("discussions"))),
            ("https://steamcommunity.com/app/620/reviews/?browsefilter=trendweek", Some(View::Hub { app: 620, tab: HubTab::Reviews })),
            ("https://steamcommunity.com/app/620/broadcasts/", Some(View::Hub { app: 620, tab: HubTab::Broadcasts })),
            ("https://steamcommunity.com/app/620/guides/", None),
            ("https://evil.example/market/", None),
        ] {
            assert_eq!(route_in_steam(url), view, "{url}");
        }
    }

    #[test]
    fn links_in_texts_lead_to_every_page_that_aurora_has() {
        let _one = crate::links::WINDOW_IN_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        crate::links::use_steam_pages(true);
        let state = client::State::default();
        let local_state = local::LocalState::default();
        for (url, page, arg) in [
            ("https://store.steampowered.com/specials", "store", "section:specials"),
            ("https://store.steampowered.com/points/shop", "store", "points"),
            ("https://store.steampowered.com/search/?term=hades", "store", "search:hades"),
            ("https://store.steampowered.com/charts/", "store", "charts:"),
            ("https://steamcommunity.com/linkfilter/?u=https%3A%2F%2Fstore.steampowered.com%2Fwishlist%2F", "store", "wishlist"),
            ("https://steamcommunity.com/id/hubsomebody/", "profile", "id:hubsomebody"),
            ("https://steamcommunity.com/profiles/76561197960287930/games/", "profile", "76561197960287930/games"),
            ("https://steamcommunity.com/app/620/guides/", "guides", "620"),
        ] {
            let mut io = Io::new(&state, &local_state, false);
            HubView::default().follow(&mut io, rich::Click::Link(url.into()));
            assert_eq!(io.open.first().map(View::to_page), Some((page.into(), Some(arg.into()))), "{url}");
        }
        assert_eq!(view_of("https://store.steampowered.com/sale/winter"), None);
    }

    #[test]
    fn pages_round_trip() {
        for v in [
            View::Hub { app: 1, tab: HubTab::All },
            View::Hub { app: 1, tab: HubTab::Screenshots },
            View::Item(5),
            View::Guides(7),
            View::Forum { app: 1, forum: String::new() },
            View::Forum { app: 1, forum: "discussions/2/".into() },
            View::Forum { app: 0, forum: "discussions/forum/1/".into() },
            View::Thread("https://steamcommunity.com/app/1/discussions/0/2/".into()),
            View::Forum { app: 0, forum: "groups/nightowls/discussions/3/".into() },
            View::Group { key: "nightowls".into(), tab: GroupTab::Overview },
            View::Group { key: "103582791429521412".into(), tab: GroupTab::Members },
            View::Achievements { app: 3, friend: None },
            View::Achievements { app: 3, friend: Some(76561197960265729) },
            View::UserFiles { user: 76561197960265729, kind: FileKind::Guides, app: 0 },
            View::UserFiles { user: 76561197960265729, kind: FileKind::Collections, app: 620 },
        ] {
            let (page, arg) = v.to_page();
            assert_eq!(View::from_page(&page, arg.as_deref()), Some(v));
        }
        assert_eq!((View::from_page("group", Some("a b")), View::from_page("group", Some("nightowls/what"))), (None, None));
        // Only Steam's own site can be a thread.
        assert_eq!(View::from_page("thread", Some("https://evil.example/x")), None);
    }

    #[test]
    fn image_prefix_link_cannot_open_lightbox() {
        let mut hv = HubView::default();
        let state = client::State::default();
        let local_state = local::LocalState::default();
        let mut io = Io::new(&state, &local_state, false);
        hv.follow(&mut io, rich::Click::Link("image:file://attacker/share/a.png".into()));
        assert_eq!(hv.lightbox, None);
        hv.follow(&mut io, rich::Click::Image("file://attacker/share/a.png".into()));
        assert_eq!(hv.lightbox, None);
        hv.follow(&mut io, rich::Click::Image("https://steamuserimages-a.akamaihd.net/x.png".into()));
        assert_eq!(hv.lightbox.as_deref(), Some("https://steamuserimages-a.akamaihd.net/x.png"));
    }
}
