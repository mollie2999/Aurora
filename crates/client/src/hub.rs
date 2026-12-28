//! Community content for the native hub pages: Workshop items, guides,
//! discussions, a game's community hub and achievement comparisons.
//!
//! Data comes from Steam's unified services where they exist
//! (`PublishedFile.*`, `Player.*`) and from steamcommunity.com pages where
//! they don't (discussion forums, guide sections, comments). Everything here
//! only reads, except [`Request::Vote`], [`Request::Favorite`],
//! [`Request::PostStatus`] and what `community_actions` does, which the user
//! starts with a button.

mod group;

pub use group::{Announced, EventLine, Events, Group, GroupPost, Join, Member, Members, POSTS, Presence, Rank, day_number, group_path};

use crate::community_actions::{self, NewTopicForm, ReplyTarget};
use crate::market::Web;
use crate::{Event, Sink};
use model::{AppId, SteamId};
use net::Connection;
use proto::*;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

const COMMUNITY: &str = "https://steamcommunity.com";
const BASE_ID: u64 = 76561197960265728;

/// Content descriptors left out of lists unless mature content is turned on
/// (sexual content; violence alone is shown, like Steam's default).
pub const MATURE: [i32; 3] = [1, 3, 4];

/// Steam's EWorkshopFileType of a collection of items.
pub const COLLECTION: u32 = 2;

/// What to ask Steam for. Send it as [`crate::Command::Hub`]; the answer
/// comes back as [`crate::Event::Hub`] and lands in [`Cache`].
#[derive(Debug, Clone)]
pub enum Request {
    /// One Workshop item or guide: previews, required items, change notes,
    /// your vote.
    Item { file_id: u64, language: String },
    /// A page of a game's Workshop items, guides, screenshots, artwork or videos.
    Files(FileQuery),
    /// A page of what someone shared (their screenshots, Workshop items…)
    /// or favorited, for one game or all, in the order asked for.
    /// Answered as [`Response::Files`] with [`user_files_key`].
    UserFiles { steam_id: SteamId, kind: FileKind, filter: UserFilter, page: u32, language: String },
    /// The games someone has shared files of (Steam's "All games" menu on
    /// their screenshots page), read from that page.
    UserFileGames { steam_id: SteamId, kind: FileKind, language: String },
    /// A guide's sections, read from its page.
    Guide { file_id: u64, language: String },
    /// Comments under a Workshop item or guide.
    FileComments { file_id: u64, creator: SteamId, start: u32 },
    /// A page of a discussion forum. `forum` is the forum's path after
    /// `/app/<id>/` (`discussions/0/`, `tradingforum/`); empty = the game's
    /// main forum. Also lists the game's other forums. With `app_id` 0 it is the
    /// whole path: of a forum of Steam itself, or of a group
    /// (`groups/<name>/discussions/0/`).
    Topics { app_id: AppId, forum: String, page: u32, language: String },
    /// A page of a discussion thread (`url` is the thread's Steam link).
    Thread { url: String, page: u32, language: String },
    /// A game's news posts.
    News { app_id: AppId, count: u32 },
    /// Someone's achievements in a game (to compare with yours).
    Achievements { steam_id: SteamId, app_id: AppId, language: String },
    /// Rate an item or guide up or down.
    Vote { file_id: u64, up: bool },
    /// Add an item or guide to your favorites, or take it out.
    Favorite { app_id: AppId, file_id: u64, add: bool },
    /// Whether you subscribe to these Workshop items of a game, and how you
    /// rated them.
    Marks { app_id: AppId, file_ids: Vec<u64> },
    /// Your friends' activity feed (`start` = 0 for the newest, else the
    /// `next` time of the page before). Read-only (madonchik123 PR #101).
    Activity { start: u64, language: String },
    /// Steam's community-wide feed of popular or recent posts (madonchik123 PR #101).
    Explore(crate::feed::ExploreQuery),
    /// Post a status for your friends (public to them, under your name),
    /// tagged with a game (`app_id` 0: none). The user starts it (madonchik123 PR #107).
    PostStatus { text: String, app_id: AppId },
    /// A group's page. `key`: its id or its name in addresses.
    Group { key: String, language: String },
    /// Its announcements and events with all their text, from the one at
    /// `offset` on, [`POSTS`] at a time. `url` is its name in addresses.
    GroupPosts { group: SteamId, url: String, offset: u32, language: String },
    /// A page of its members, all or those who are found with `search`.
    GroupMembers { key: String, page: u32, search: String, language: String },
    /// What it has planned in a month, and what is over.
    GroupEvents { key: String, year: i64, month: u32, language: String },
    /// What people wrote about it, `count` at a time.
    GroupComments { group: SteamId, start: u32, count: u32 },
    /// Accept or ignore an invitation to a group.
    AnswerGroupInvite { group: SteamId, accept: bool },
    /// Join a group, or ask its officers to. `key` as in [`Request::Group`].
    JoinGroup { group: SteamId, key: String },
    LeaveGroup { group: SteamId },
    /// Answer a discussion. This and the next two are public, under the name of
    /// the account. They are answered with [`Response::Posted`] and never sent twice.
    Reply { thread_url: String, target: ReplyTarget, text: String },
    /// Start a discussion. `key` names the forum for the answer.
    NewTopic { key: String, form: NewTopicForm, subject: String, text: String, subforum: Option<String> },
    /// Write a comment on the page of a group.
    GroupComment { group: SteamId, text: String },
}

#[derive(Debug, Clone)]
pub enum Response {
    Item { file_id: u64, result: Result<Item, String> },
    Files { key: String, result: Result<FilePage, String> },
    UserFileGames { steam_id: SteamId, kind: FileKind, result: Result<Vec<(AppId, String)>, String> },
    Guide { file_id: u64, result: Result<Guide, String> },
    FileComments { file_id: u64, result: Result<model::Comments, String> },
    Topics { key: String, result: Result<TopicPage, String> },
    Thread { key: String, result: Result<Thread, String> },
    News { app_id: AppId, result: Result<Vec<News>, String> },
    Achievements { steam_id: SteamId, app_id: AppId, result: Result<Vec<model::Achievement>, String> },
    Voted { file_id: u64, up: bool, result: Result<(), String> },
    Favorited { file_id: u64, add: bool, result: Result<(), String> },
    Marks { marks: Vec<(u64, Mark)> },
    Activity { start: u64, result: Result<crate::feed::Feed, String> },
    Explore { key: String, result: Result<crate::feed::Feed, String> },
    StatusPosted { result: Result<(), String> },
    Group { key: String, result: Result<Group, String> },
    GroupPosts { group: SteamId, offset: u32, result: Result<Vec<GroupPost>, String> },
    GroupMembers { key: String, result: Result<Members, String> },
    GroupEvents { key: String, result: Result<Events, String> },
    GroupComments { group: SteamId, start: u32, count: u32, result: Result<model::Comments, String> },
    /// What Steam said about a change of the account's place in a group.
    GroupChanged { group: SteamId, result: Result<(), String> },
    /// What Steam said about something that was written. `to` is the address of
    /// the discussion, the key of the forum or [`comments_key`]; the result is
    /// the address of a new discussion, or empty.
    Posted { to: String, result: Result<String, String> },
}

/// What you have to do with a shared file, as far as it is known.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Mark {
    pub subscribed: Option<bool>,
    /// Your vote: `Some(true)` up, `Some(false)` down.
    pub vote: Option<bool>,
    pub reported: bool,
}

/// Kinds of shared files a game can have.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum FileKind {
    #[default]
    Items,
    Collections,
    Art,
    Videos,
    Screenshots,
    Guides,
}

impl FileKind {
    /// Steam's EPublishedFileInfoMatchingFileType.
    fn matching(self) -> u32 {
        match self {
            FileKind::Items => 0,
            FileKind::Collections => 1,
            FileKind::Art => 2,
            FileKind::Videos => 3,
            FileKind::Screenshots => 4,
            FileKind::Guides => 11,
        }
    }
}

/// How someone's files are filtered and ordered, like the controls on
/// their screenshots page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct UserFilter {
    /// One game's files; 0 = all games.
    pub app_id: AppId,
    /// Their favorites instead of what they shared.
    pub favorites: bool,
    pub sort: UserSort,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum UserSort {
    MostPopular,
    #[default]
    Newest,
    Oldest,
}

impl UserSort {
    pub const ALL: [UserSort; 3] = [UserSort::MostPopular, UserSort::Newest, UserSort::Oldest];

    /// GetUserFiles' sort name.
    fn method(self) -> &'static str {
        match self {
            UserSort::MostPopular => "score",
            UserSort::Newest => "created",
            UserSort::Oldest => "createdasc",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
pub struct FileQuery {
    pub app_id: AppId,
    pub kind: FileKind,
    /// Steam's EPublishedFileQueryType (0 top rated, 1 newest, 3 trending,
    /// 9 most subscribed, 12 text search, 21 recently updated).
    pub sort: u32,
    /// For trending: how many days back (0 = Steam's default).
    pub days: u32,
    pub page: u32,
    pub per_page: u32,
    pub search: String,
    pub tags: Vec<String>,
    pub language: String,
    /// Include sexual content.
    pub mature: bool,
}

impl FileQuery {
    /// Cache key for this query.
    pub fn key(&self) -> String {
        format!("{self:?}")
    }
}

/// One entry in a list of shared files.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct FileEntry {
    pub id: u64,
    pub app_id: AppId,
    pub title: String,
    pub preview: Option<String>,
    /// Full-size image (screenshots, artwork).
    pub image: Option<String>,
    pub youtube: Option<String>,
    pub description: String,
    pub creator: SteamId,
    pub size: u64,
    pub subscriptions: u64,
    pub favorited: u64,
    pub views: u64,
    pub created: u64,
    pub updated: u64,
    pub votes_up: u32,
    pub votes_down: u32,
    pub score: f32,
    pub comments: u32,
    pub tags: Vec<String>,
    /// Flagged by Steam as sexual content.
    pub mature: bool,
    /// The kinds of content in it that somebody may not want to see, by Steam's numbers.
    pub kinds: Vec<u32>,
    pub spoiler: bool,
    /// The awards it was given, by Steam's number, and how many of each. Only
    /// with the page of the file itself.
    #[serde(default)]
    pub awards: Vec<(u32, u32)>,
}

impl FileEntry {
    /// Steam's star rating, 0–5 (`None` = not enough ratings yet).
    pub fn stars(&self) -> Option<u8> {
        stars(self.votes_up, self.votes_down)
    }
}

/// Steam shows stars once an item has a few ratings.
pub fn stars(up: u32, down: u32) -> Option<u8> {
    let total = up + down;
    if total < 3 {
        return None;
    }
    Some((up as f32 / total as f32 * 5.0).round().clamp(1.0, 5.0) as u8)
}

#[derive(Debug, Clone, Default)]
pub struct FilePage {
    pub total: u64,
    pub items: Vec<FileEntry>,
}

#[derive(Debug, Clone, Default)]
pub struct Preview {
    pub url: Option<String>,
    pub youtube: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct ChangeNote {
    pub time: u64,
    pub text: String,
}

/// A Workshop item or guide with everything its page shows.
#[derive(Debug, Clone, Default)]
pub struct Item {
    pub entry: FileEntry,
    pub app_name: String,
    /// Description in Steam's BBCode.
    pub description: String,
    pub previews: Vec<Preview>,
    /// Items this one needs, or those of a collection, in Steam's order.
    pub required: Vec<FileEntry>,
    pub change_notes: Vec<ChangeNote>,
    pub change_total: u32,
    pub lifetime_subscriptions: u64,
    pub file_type: u32,
    /// Your vote: `Some(true)` up, `Some(false)` down.
    pub my_vote: Option<bool>,
    pub subscribed: bool,
    pub banned: bool,
}

#[derive(Debug, Clone, Default)]
pub struct Section {
    pub title: String,
    /// Steam's HTML.
    pub html: String,
}

#[derive(Debug, Clone, Default)]
pub struct Guide {
    pub title: String,
    pub authors: String,
    pub overview: String,
    pub sections: Vec<Section>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Forum {
    pub name: String,
    /// Path after `/app/<id>/`, e.g. `discussions/0/`. The forum of a game's
    /// Workshop stands elsewhere: it has its whole address here.
    pub path: String,
    pub threads: u64,
}

#[derive(Debug, Clone, Default)]
pub struct Topic {
    pub id: u64,
    pub title: String,
    pub author: String,
    pub replies: u32,
    pub last_post: u64,
    pub pinned: bool,
    pub locked: bool,
    /// The first lines of the opening post.
    pub preview: String,
    pub url: String,
    pub awards: u32,
    /// The question in it was answered.
    pub answered: bool,
}

#[derive(Debug, Clone, Default)]
pub struct TopicPage {
    /// The name of the game, as the page has it.
    pub game: String,
    pub forum: String,
    pub total: u64,
    pub page_size: u32,
    pub topics: Vec<Topic>,
    pub forums: Vec<Forum>,
    /// What is needed to start a discussion here.
    pub new_topic: Option<NewTopicForm>,
}

#[derive(Debug, Clone, Default)]
pub struct Post {
    pub id: u64,
    pub author: SteamId,
    pub name: String,
    pub avatar: Option<String>,
    pub time: u64,
    /// Steam's HTML.
    pub html: String,
    pub awards: u32,
    /// The author has the game.
    pub owns: bool,
    /// Who changed it last, and when.
    pub edited: Option<(String, u64)>,
    /// The text as it was typed, for a quote. Empty: the page does not have it.
    pub raw: String,
}

#[derive(Debug, Clone, Default)]
pub struct Thread {
    /// The name of the game, as the page has it.
    pub game: String,
    pub title: String,
    pub forum: String,
    pub forum_url: String,
    pub op: Post,
    pub posts: Vec<Post>,
    pub total: u32,
    pub page_size: u32,
    pub locked: bool,
    pub pinned: bool,
    /// Other topics of the forum: title, replies, address.
    pub more: Vec<(String, u32, String)>,
    /// Where an answer goes. `None`: the discussion takes none.
    pub reply: Option<ReplyTarget>,
}

#[derive(Debug, Clone, Default)]
pub struct News {
    pub id: String,
    pub title: String,
    pub url: String,
    pub author: String,
    /// BBCode or HTML.
    pub contents: String,
    pub feed: String,
    pub time: u64,
    pub external: bool,
}

pub fn user_files_key(steam_id: SteamId, kind: FileKind, filter: UserFilter, page: u32) -> String {
    format!("user{steam_id}/{kind:?}/{}/{}/{:?}#{page}", filter.app_id, filter.favorites, filter.sort)
}

/// Someone's page of this kind of file on steamcommunity.com.
fn user_files_url(steam_id: SteamId, kind: FileKind, language: &str) -> String {
    let (path, section) = match kind {
        FileKind::Screenshots => ("screenshots", ""),
        FileKind::Art => ("images", ""),
        FileKind::Videos => ("videos", ""),
        FileKind::Guides => ("myworkshopfiles", "&section=guides"),
        FileKind::Collections => ("myworkshopfiles", "&section=collections"),
        FileKind::Items => ("myworkshopfiles", ""),
    };
    let lang = if language.is_empty() { "english" } else { language };
    format!("{COMMUNITY}/profiles/{steam_id}/{path}/?l={lang}{section}")
}

/// The game menu on someone's files page: each
/// `SelectSharedFilesContentFilter({ 'appid': '730' });">Counter-Strike 2</div>`,
/// without "All games".
fn parse_user_file_games(html: &str) -> Vec<(AppId, String)> {
    const MARK: &str = "SelectSharedFilesContentFilter({ 'appid': '";
    let mut out: Vec<(AppId, String)> = Vec::new();
    let mut rest = html;
    while let Some(i) = rest.find(MARK) {
        rest = &rest[i + MARK.len()..];
        let Some(app) = rest.split('\'').next().and_then(|a| a.parse::<AppId>().ok()) else { continue };
        let name = rest.split_once("\">").map(|x| x.1).and_then(|s| s.split("</div>").next()).map(|s| decode(s.trim())).unwrap_or_default();
        if app != 0 && !name.is_empty() && !out.iter().any(|(a, _)| *a == app) {
            out.push((app, name));
        }
    }
    out
}

pub fn topics_key(app_id: AppId, forum: &str, page: u32) -> String {
    format!("{app_id}/{forum}#{page}")
}

/// Cache key of a page of a group's members.
pub fn members_key(key: &str, page: u32, search: &str) -> String {
    format!("{key}#{page}#{search}")
}

/// Cache key of a month of a group.
pub fn events_key(key: &str, year: i64, month: u32) -> String {
    format!("{key}#{year}-{month}")
}

/// The name of the comments of a group in [`Response::Posted`].
pub fn comments_key(group: SteamId) -> String {
    format!("group:{group}")
}

pub fn thread_key(url: &str, page: u32) -> String {
    format!("{url}#{page}")
}

/// Everything loaded so far, kept in [`crate::State::hub`].
#[derive(Debug, Clone, Default)]
pub struct Cache {
    pub items: crate::read_cache::ReadCache<u64, Result<Item, String>, 64>,
    pub files: crate::read_cache::ReadCache<String, Result<FilePage, String>, 64>,
    /// The games someone has shared each kind of file of.
    pub user_file_games: crate::read_cache::ReadCache<(SteamId, FileKind), Result<Vec<(AppId, String)>, String>, 32>,
    pub guides: crate::read_cache::ReadCache<u64, Result<Guide, String>, 32>,
    pub comments: crate::read_cache::ReadCache<u64, Result<model::Comments, String>, 64>,
    pub topics: crate::read_cache::ReadCache<String, Result<TopicPage, String>, 64>,
    pub threads: crate::read_cache::ReadCache<String, Result<Thread, String>, 64>,
    pub news: crate::read_cache::ReadCache<AppId, Result<Vec<News>, String>, 64>,
    pub achievements: crate::read_cache::ReadCache<(SteamId, AppId), Result<Vec<model::Achievement>, String>, 32>,
    /// Favorites you changed this session.
    pub favorites: HashMap<u64, bool>,
    /// What you have to do with files, as Steam answered or as you changed it.
    pub marks: HashMap<u64, Mark>,
    /// Pages of your friends' activity by their start time.
    pub activity: crate::read_cache::ReadCache<u64, Result<crate::feed::Feed, String>, 64>,
    /// Pages of the community-wide feed by [`crate::feed::ExploreQuery::key`].
    pub explore: crate::read_cache::ReadCache<String, Result<crate::feed::Feed, String>, 64>,
    pub groups: crate::read_cache::ReadCache<String, Result<Group, String>, 32>,
    /// By the group and the first one.
    pub group_posts: crate::read_cache::ReadCache<(SteamId, u32), Result<Vec<GroupPost>, String>, 64>,
    /// By [`members_key`].
    pub group_members: crate::read_cache::ReadCache<String, Result<Members, String>, 32>,
    /// By [`events_key`].
    pub group_events: crate::read_cache::ReadCache<String, Result<Events, String>, 32>,
    /// By the group, the first one and how many were asked for.
    pub group_comments: crate::read_cache::ReadCache<(SteamId, u32, u32), Result<model::Comments, String>, 64>,
    /// Per group: how many answers about the account's place in it have come, and the last one.
    pub group_changed: HashMap<SteamId, (u32, Result<(), String>)>,
    /// The same for what was written, by the `to` of [`Response::Posted`].
    pub posted: HashMap<String, (u32, Result<String, String>)>,
}

impl Cache {
    /// The account's place in these groups is another one now. Their pages say
    /// what it may do there, so they are read again.
    pub(crate) fn place_changed(&mut self, groups: &HashSet<SteamId>) {
        // A group that could not be read may be one of them.
        self.groups.retain(|_, g| g.as_ref().is_ok_and(|g| !groups.contains(&g.id)));
        // So may one that is not known by the name in an address.
        let others: HashSet<String> = self.groups.iter().filter_map(|(key, g)| Some([key.to_lowercase(), g.as_ref().ok()?.url.to_lowercase()])).flatten().collect();
        let other = |name: Option<&str>| name.is_some_and(|name| others.contains(&name.to_lowercase()));
        self.group_members.retain(|key, _| other(key.split('#').next()));
        let stays = |key: &str| key.split_once("/groups/").or_else(|| key.split_once("/gid/")).is_none_or(|(_, path)| other(path.split('/').next()));
        self.topics.retain(|key, _| stays(key));
        self.threads.retain(|key, _| stays(key));
    }

    /// Items that are subscribed to now, or no longer.
    pub fn subscribe(&mut self, ids: &[u64], on: bool) {
        for id in ids {
            self.marks.entry(*id).or_default().subscribed = Some(on);
        }
    }

    pub fn apply(&mut self, r: &Response) {
        match r {
            Response::Item { file_id, result } => {
                self.items.insert(*file_id, result.clone());
            }
            Response::Files { key, result } => {
                self.files.insert(key.clone(), result.clone());
            }
            Response::UserFileGames { steam_id, kind, result } => {
                self.user_file_games.insert((*steam_id, *kind), result.clone());
            }
            Response::Guide { file_id, result } => {
                self.guides.insert(*file_id, result.clone());
            }
            Response::FileComments { file_id, result } => {
                self.comments.insert(*file_id, result.clone());
            }
            Response::Topics { key, result } => {
                self.topics.insert(key.clone(), result.clone());
            }
            Response::Thread { key, result } => {
                self.threads.insert(key.clone(), result.clone());
            }
            Response::News { app_id, result } => {
                self.news.insert(*app_id, result.clone());
            }
            Response::Achievements { steam_id, app_id, result } => {
                self.achievements.insert((*steam_id, *app_id), result.clone());
            }
            Response::Voted { file_id, up, result: Ok(()) } => {
                self.marks.entry(*file_id).or_default().vote = Some(*up);
                if let Some(Ok(item)) = self.items.get_mut(file_id) {
                    // Move our vote over in the counts.
                    match item.my_vote {
                        Some(true) => item.entry.votes_up = item.entry.votes_up.saturating_sub(1),
                        Some(false) => item.entry.votes_down = item.entry.votes_down.saturating_sub(1),
                        None => {}
                    }
                    if *up {
                        item.entry.votes_up += 1;
                    } else {
                        item.entry.votes_down += 1;
                    }
                    item.my_vote = Some(*up);
                }
            }
            Response::Favorited { file_id, add, result: Ok(()) } => {
                self.favorites.insert(*file_id, *add);
            }
            Response::Marks { marks } => self.marks.extend(marks.iter().copied()),
            Response::Activity { start, result } => {
                self.activity.insert(*start, result.clone());
            }
            Response::Explore { key, result } => {
                self.explore.insert(key.clone(), result.clone());
            }
            Response::StatusPosted { result } => {
                // The feed changed: read it again.
                if result.is_ok() {
                    self.activity.clear();
                }
            }
            Response::Group { key, result } => {
                self.groups.insert(key.clone(), result.clone());
            }
            Response::GroupPosts { group, offset, result } => {
                self.group_posts.insert((*group, *offset), result.clone());
            }
            Response::GroupMembers { key, result } => {
                self.group_members.insert(key.clone(), result.clone());
            }
            Response::GroupEvents { key, result } => {
                self.group_events.insert(key.clone(), result.clone());
            }
            Response::GroupComments { group, start, count, result } => {
                self.group_comments.insert((*group, *start, *count), result.clone());
            }
            Response::GroupChanged { group, result } => {
                let e = self.group_changed.entry(*group).or_insert((0, Ok(())));
                *e = (e.0 + 1, result.clone());
            }
            Response::Posted { to, result } => {
                // The pages it can stand on are read again, also when nobody knows whether it was posted.
                if result.as_ref().err().is_none_or(|e| e == community_actions::UNSURE) {
                    self.topics.clear();
                    self.threads.retain(|key, _| key.rsplit_once('#').is_none_or(|(url, _)| url != to));
                    self.group_comments.retain(|(group, ..), _| comments_key(*group) != *to);
                }
                let e = self.posted.entry(to.clone()).or_insert((0, Ok(String::new())));
                *e = (e.0 + 1, result.clone());
            }
            Response::Voted { .. } | Response::Favorited { .. } => {}
        }
    }
}

/// Steam's ELanguage number for a language name (`english`, `russian`).
pub fn language_id(name: &str) -> i32 {
    match name {
        "german" => 1,
        "french" => 2,
        "italian" => 3,
        "koreana" => 4,
        "spanish" => 5,
        "schinese" => 6,
        "tchinese" => 7,
        "russian" => 8,
        "japanese" => 10,
        "portuguese" => 11,
        "polish" => 14,
        "ukrainian" => 22,
        _ => 0,
    }
}

/// Items per page of someone's files.
pub const USER_PAGE: u32 = 30;

/// Ask Steam for names and avatars (they arrive as persona updates).
fn want_personas(conn: &Connection, ids: Vec<SteamId>) {
    let mut ids: Vec<SteamId> = ids.into_iter().filter(|i| *i > BASE_ID).collect();
    ids.sort_unstable();
    ids.dedup();
    if !ids.is_empty() {
        let _ = conn.send(net::emsg::CLIENT_REQUEST_FRIEND_DATA, &CMsgClientRequestFriendData { persona_state_requested: Some(crate::session::PERSONA_FLAGS), friends: ids });
    }
}

fn guide_url(file_id: u64, language: &str) -> String {
    let mut url = reqwest::Url::parse(&format!("{COMMUNITY}/sharedfiles/filedetails/")).expect("static Steam URL");
    url.query_pairs_mut()
        .append_pair("id", &file_id.to_string())
        .append_pair("l", language);
    url.into()
}

fn topics_url(app_id: AppId, forum: &str, page: u32, language: &str) -> Result<String, String> {
    let path = if forum.is_empty() { "discussions/" } else { forum };
    if path.starts_with('/') || path.contains('?') || path.contains('#') || path.contains("://") || path.contains('\\') {
        return Err("not a forum".to_string());
    }
    // The forums of Steam itself and of groups belong to no game: "discussions/forum/1/".
    let page_of = if app_id == 0 { path.to_owned() } else { format!("app/{app_id}/{path}") };
    let mut url = crate::market::validate_steam_url(&format!("{COMMUNITY}/{page_of}"), "steamcommunity.com")
        .map_err(|_| "not a forum".to_string())?;
    if url.query().is_some() || url.fragment().is_some() {
        return Err("not a forum".to_string());
    }
    url.query_pairs_mut()
        .append_pair("fp", &page.max(1).to_string())
        .append_pair("l", language);
    Ok(url.into())
}

fn thread_url(url: &str, page: u32, language: &str) -> Result<String, String> {
    let mut parsed = crate::market::validate_steam_url(url, "steamcommunity.com")
        .map_err(|_| "not a Steam discussion".to_string())?;
    if parsed.query().is_some() || parsed.fragment().is_some() {
        return Err("not a Steam discussion".to_string());
    }
    parsed
        .query_pairs_mut()
        .append_pair("ctp", &page.max(1).to_string())
        .append_pair("l", language);
    Ok(parsed.into())
}

/// What the community's pages answer without the connection to Steam. `web`
/// may be signed out. `None`: the request needs the connection.
pub async fn read_page(web: &Web, req: &Request) -> Option<Response> {
    Some(match req {
        Request::UserFileGames { steam_id, kind, language } => {
            let result = crate::market::page(web, &user_files_url(*steam_id, *kind, language)).await.map(|b| parse_user_file_games(&b));
            Response::UserFileGames { steam_id: *steam_id, kind: *kind, result }
        }
        Request::Guide { file_id, language } => {
            let result = crate::market::page(web, &guide_url(*file_id, language)).await.and_then(|b| parse_guide(&b));
            Response::Guide { file_id: *file_id, result }
        }
        Request::FileComments { file_id, creator, start } => Response::FileComments { file_id: *file_id, result: file_comments(web, *file_id, *creator, *start).await },
        Request::Topics { app_id, forum, page, language } => {
            let result = match topics_url(*app_id, forum, *page, language) {
                Ok(url) => crate::market::page(web, &url).await.and_then(|b| parse_topics(&b, *app_id)),
                Err(e) => Err(e),
            };
            Response::Topics { key: topics_key(*app_id, forum, *page), result }
        }
        Request::Thread { url, page, language } => {
            let result = match thread_url(url, *page, language) {
                Ok(full) => crate::market::page(web, &full).await.and_then(|b| parse_thread(&b)),
                Err(e) => Err(e),
            };
            Response::Thread { key: thread_key(url, *page), result }
        }
        Request::News { app_id, count } => Response::News { app_id: *app_id, result: news(*app_id, *count).await },
        Request::Explore(q) => Response::Explore { key: q.key(), result: crate::feed::explore(web, q).await },
        Request::Group { key, language } => Response::Group { key: key.clone(), result: group::group(web, key, language).await },
        Request::GroupPosts { group, url, offset, language } => Response::GroupPosts { group: *group, offset: *offset, result: group::posts(*group, url, *offset, language).await },
        Request::GroupMembers { key, page, search, language } => Response::GroupMembers { key: members_key(key, *page, search), result: group::members(web, key, *page, search, language).await },
        Request::GroupEvents { key, year, month, language } => Response::GroupEvents { key: events_key(key, *year, *month), result: group::events(web, key, (*year, *month), language).await },
        Request::GroupComments { group, start, count } => Response::GroupComments { group: *group, start: *start, count: *count, result: crate::social::thread(&web.http, "Clan", *group, *start, *count).await },
        _ => return None,
    })
}

/// Run one request; called by the session with the signed-in web session.
pub(crate) async fn handle(conn: Connection, me: SteamId, web: Result<Arc<Web>, String>, req: Request, sink: Sink) {
    let anon = Arc::new(Web::anonymous());
    let web_or_anon = web.clone().unwrap_or(anon);
    let out = |r: Response| sink(Event::Hub(r));
    if let Some(answer) = read_page(&web_or_anon, &req).await {
        return out(match (answer, req) {
            (Response::Explore { key, mut result }, Request::Explore(q)) => {
                if let Ok(feed) = &mut result {
                    complete(&conn, me, &mut feed.posts, &q.language).await;
                }
                Response::Explore { key, result }
            }
            (Response::Group { key, result }, _) => {
                if let Ok(group) = &result {
                    want_personas(&conn, group.member_ids.iter().take(48).copied().collect());
                }
                Response::Group { key, result }
            }
            (answer, _) => answer,
        });
    }
    match req {
        Request::Item { file_id, language } => {
            let result = item(&conn, me, file_id, &language).await;
            if let Ok(i) = &result {
                let mut ids = vec![i.entry.creator];
                ids.extend(i.required.iter().map(|r| r.creator));
                want_personas(&conn, ids);
            }
            out(Response::Item { file_id, result });
        }
        Request::Files(q) => {
            let key = q.key();
            let result = files(&conn, &q).await;
            if let Ok(p) = &result {
                want_personas(&conn, p.items.iter().map(|i| i.creator).collect());
            }
            out(Response::Files { key, result });
        }
        Request::UserFiles { steam_id, kind, filter, page, language } => {
            let key = user_files_key(steam_id, kind, filter, page);
            let req = CPublishedFileGetUserFilesRequest {
                steamid: Some(steam_id),
                appid: Some(filter.app_id),
                page: Some(page.max(1)),
                numperpage: Some(USER_PAGE),
                r#type: Some(if filter.favorites { "myfavorites" } else { "myfiles" }.into()),
                sortmethod: Some(filter.sort.method().into()),
                filetype: Some(kind.matching()),
                language: Some(language_id(&language)),
                excluded_content_descriptors: MATURE.to_vec(),
                return_vote_data: Some(true),
                return_tags: Some(true),
                return_previews: Some(true),
                return_short_description: Some(true),
                ..Default::default()
            };
            let result = match conn.call::<_, CPublishedFileGetUserFilesResponse>("PublishedFile.GetUserFiles#1", &req).await {
                Ok(r) => Ok(FilePage { total: r.total() as u64, items: r.publishedfiledetails.iter().filter(|d| d.result() == 1).map(entry).filter(|e| !e.mature).collect() }),
                Err(net::Error::EResult(code, _)) if code == net::eresult::ACCESS_DENIED => Err("private".to_string()),
                Err(e) => Err(e.to_string()),
            };
            out(Response::Files { key, result });
        }
        Request::Achievements { steam_id, app_id, language } => {
            let result = achievements(&conn, steam_id, app_id, &language).await;
            out(Response::Achievements { steam_id, app_id, result });
        }
        Request::Vote { file_id, up } => {
            let r: Result<CPublishedFileVoteResponse, _> = conn.call("PublishedFile.Vote#1", &CPublishedFileVoteRequest { publishedfileid: Some(file_id), vote_up: Some(up) }).await;
            out(Response::Voted { file_id, up, result: r.map(|_| ()).map_err(|e| e.to_string()) });
        }
        Request::Favorite { app_id, file_id, add } => {
            let result = match web {
                Ok(w) => favorite(&w, app_id, file_id, add).await,
                Err(e) => Err(e),
            };
            out(Response::Favorited { file_id, add, result });
        }
        Request::Marks { app_id, file_ids } => out(Response::Marks { marks: marks(&conn, app_id, &file_ids).await }),
        Request::Activity { start, language } => {
            let result = match web {
                Ok(w) => crate::feed::activity(&w, me, start, &language).await,
                Err(e) => Err(e),
            };
            if let Ok(f) = &result {
                want_personas(&conn, f.posts.iter().map(|p| p.author).collect());
            }
            out(Response::Activity { start, result });
        }
        Request::PostStatus { text, app_id } => {
            let result = match web {
                Ok(w) => crate::feed::post_status(&w, me, &text, app_id).await,
                Err(e) => Err(e),
            };
            out(Response::StatusPosted { result });
        }
        Request::AnswerGroupInvite { group, accept } => out(Response::GroupChanged { group, result: community_actions::answer_invite(&conn, group, accept).await }),
        Request::JoinGroup { group, key } => {
            let result = match web {
                Ok(w) => community_actions::join(&w, &key).await,
                Err(e) => Err(e),
            };
            out(Response::GroupChanged { group, result });
        }
        Request::LeaveGroup { group } => {
            let result = match web {
                Ok(w) => community_actions::leave(&w, me, group).await,
                Err(e) => Err(e),
            };
            out(Response::GroupChanged { group, result });
        }
        Request::Reply { thread_url, target, text } => {
            let result = match web {
                Ok(w) => community_actions::reply(&w, &thread_url, &target, &text).await,
                Err(e) => Err(e),
            };
            out(Response::Posted { to: thread_url, result: result.map(|_| String::new()) });
        }
        Request::NewTopic { key, form, subject, text, subforum } => {
            let result = match web {
                Ok(w) => community_actions::new_topic(&w, &form, &subject, &text, subforum.as_deref()).await,
                Err(e) => Err(e),
            };
            out(Response::Posted { to: key, result });
        }
        Request::GroupComment { group, text } => {
            let result = match web {
                Ok(w) => community_actions::group_comment(&w, group, &text).await,
                Err(e) => Err(e),
            };
            out(Response::Posted { to: comments_key(group), result: result.map(|_| String::new()) });
        }
        // Answered by `read_page`.
        _ => {}
    }
}

/// Ask Steam about the shared files among posts: the page leaves most authors
/// out, and does not say how you rated them.
pub(crate) async fn complete(conn: &Connection, me: SteamId, posts: &mut [crate::feed::Post], language: &str) {
    let ids: Vec<u64> = posts.iter().filter(|p| p.file_id != 0).map(|p| p.file_id).collect();
    if !ids.is_empty() {
        let (found, votes) = tokio::join!(details(conn, ids.clone(), language, false), async { if me == 0 { Vec::new() } else { votes(conn, &ids).await } });
        for d in found.iter().flatten().filter(|d| d.result() == 1) {
            for p in posts.iter_mut().filter(|p| p.file_id == d.publishedfileid()) {
                crate::feed::fill_from_details(p, d.creator(), d.file_type(), d.title(), d.time_created() as u64);
            }
        }
        for (id, mark) in votes {
            posts.iter_mut().filter(|p| p.file_id == id).for_each(|p| p.my_vote = mark.vote);
        }
    }
    want_personas(conn, posts.iter().map(|p| p.author).collect());
}

/// How you rated these files, and whether you reported them.
async fn votes(conn: &Connection, ids: &[u64]) -> Vec<(u64, Mark)> {
    let answer: Result<CPublishedFileGetUserVoteSummaryResponse, _> = conn.call("PublishedFile.GetUserVoteSummary#1", &CPublishedFileGetUserVoteSummaryRequest { publishedfileids: ids.to_vec() }).await;
    let vote = |s: &c_published_file_get_user_vote_summary_response::VoteSummary| if s.vote_for() { Some(true) } else if s.vote_against() { Some(false) } else { None };
    answer.map(|r| r.summaries.iter().map(|s| (s.publishedfileid(), Mark { subscribed: None, vote: vote(s), reported: s.reported() })).collect()).unwrap_or_default()
}

/// What you have to do with items of a game's Workshop. An item that Steam says
/// nothing about is left out.
async fn marks(conn: &Connection, app_id: AppId, ids: &[u64]) -> Vec<(u64, Mark)> {
    let mut out: HashMap<u64, Mark> = HashMap::new();
    for ids in ids.chunks(100) {
        let ask = CPublishedFileAreFilesInSubscriptionListRequest { appid: Some(app_id), publishedfileids: ids.to_vec(), listtype: Some(1), ..Default::default() };
        let (lists, votes) = tokio::join!(conn.call::<_, CPublishedFileAreFilesInSubscriptionListResponse>("PublishedFile.AreFilesInSubscriptionList#1", &ask), votes(conn, ids));
        out.extend(votes);
        match lists {
            Ok(r) => r.files.iter().for_each(|f| out.entry(f.publishedfileid()).or_default().subscribed = Some(f.inlist())),
            Err(e) => tracing::warn!("subscriptions of {app_id}: {e}"),
        }
    }
    out.into_iter().collect()
}

pub(crate) fn valid_http_url(raw: &str) -> Option<String> {
    let s = raw.trim();
    if s.chars().any(|c| c.is_control()) {
        return None;
    }
    let rest = if s.get(..8).is_some_and(|p| p.eq_ignore_ascii_case("https://")) {
        &s[8..]
    } else if s.get(..7).is_some_and(|p| p.eq_ignore_ascii_case("http://")) {
        &s[7..]
    } else {
        return None;
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty() || authority.contains('\\') {
        return None;
    }
    let parsed = reqwest::Url::parse(s).ok()?;
    if !matches!(parsed.scheme(), "https" | "http") || parsed.host_str().is_none_or(|h| h.is_empty()) {
        return None;
    }
    Some(s.to_string())
}

fn valid_youtube_id(raw: &str) -> Option<String> {
    let id = raw.trim();
    (!id.is_empty() && id.len() <= 64 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')).then(|| id.to_string())
}

pub(crate) fn entry(d: &PublishedFileDetails) -> FileEntry {
    let votes = d.vote_data.as_ref();
    let youtube = valid_youtube_id(d.youtubevideoid());
    FileEntry {
        id: d.publishedfileid(),
        app_id: d.consumer_appid(),
        title: d.title().to_string(),
        preview: valid_http_url(d.preview_url()),
        image: valid_http_url(d.image_url()).or_else(|| (d.file_type() == 5).then(|| valid_http_url(d.file_url())).flatten()),
        youtube,
        description: d.short_description().to_string(),
        creator: d.creator(),
        size: d.file_size(),
        subscriptions: d.subscriptions() as u64,
        favorited: d.favorited() as u64,
        views: d.views() as u64,
        created: d.time_created() as u64,
        updated: d.time_updated() as u64,
        votes_up: votes.map(|v| v.votes_up()).unwrap_or(0),
        votes_down: votes.map(|v| v.votes_down()).unwrap_or(0),
        score: votes.map(|v| v.score()).unwrap_or(0.0),
        comments: d.num_comments_public().max(0) as u32,
        tags: d.tags.iter().filter(|t| !t.adminonly()).map(|t| if t.display_name().is_empty() { t.tag() } else { t.display_name() }.to_string()).filter(|t| !t.is_empty()).collect(),
        mature: d.maybe_inappropriate_sex() || d.content_descriptorids.iter().any(|c| MATURE.contains(c)),
        kinds: d.content_descriptorids.iter().map(|c| *c as u32).collect(),
        spoiler: d.spoiler_tag(),
        awards: d.reactions.iter().map(|r| (r.reactionid(), r.count())).filter(|r| r.1 > 0).collect(),
    }
}

async fn files(conn: &Connection, q: &FileQuery) -> Result<FilePage, String> {
    let search = q.search.trim();
    let req = CPublishedFileQueryFilesRequest {
        query_type: Some(if search.is_empty() { q.sort } else { 12 }),
        page: Some(q.page.max(1)),
        numperpage: Some(q.per_page.clamp(1, 100)),
        creator_appid: (q.kind == FileKind::Items).then_some(q.app_id),
        appid: Some(q.app_id),
        filetype: Some(q.kind.matching()),
        search_text: Some(search.to_string()).filter(|s| !s.is_empty()),
        days: Some(q.days).filter(|d| *d > 0),
        include_recent_votes_only: Some(q.sort == 3 && q.days > 0),
        requiredtags: q.tags.clone(),
        match_all_tags: Some(true),
        excluded_content_descriptors: if q.mature { vec![] } else { MATURE.to_vec() },
        language: Some(language_id(&q.language)),
        return_previews: Some(true),
        return_short_description: Some(true),
        return_vote_data: Some(true),
        return_tags: Some(true),
        return_details: Some(true),
        ..Default::default()
    };
    let r: CPublishedFileQueryFilesResponse = conn.call("PublishedFile.QueryFiles#1", &req).await.map_err(|e| e.to_string())?;
    let items = r.publishedfiledetails.iter().filter(|d| d.result() == 1 || d.result == None).map(entry).filter(|e| q.mature || !e.mature).collect();
    Ok(FilePage { total: r.total() as u64, items })
}

async fn details(conn: &Connection, ids: Vec<u64>, language: &str, full: bool) -> Result<Vec<PublishedFileDetails>, String> {
    let req = CPublishedFileGetDetailsRequest {
        publishedfileids: ids,
        includetags: Some(true),
        includeadditionalpreviews: Some(full),
        includechildren: Some(full),
        includevotes: Some(true),
        includereactions: Some(full),
        short_description: Some(!full),
        language: Some(language_id(language)),
        ..Default::default()
    };
    let r: CPublishedFileGetDetailsResponse = conn.call("PublishedFile.GetDetails#1", &req).await.map_err(|e| e.to_string())?;
    Ok(r.publishedfiledetails)
}

/// Shared files by id, without the ones that are gone, private or unlisted.
pub(crate) async fn file_entries(conn: &Connection, ids: Vec<u64>, language: &str) -> Result<Vec<FileEntry>, String> {
    Ok(details(conn, ids, language, false).await?.iter().filter(|d| d.result() == 1 && !matches!(d.visibility(), 2 | 3)).map(entry).collect())
}

async fn item(conn: &Connection, me: SteamId, file_id: u64, language: &str) -> Result<Item, String> {
    let d = details(conn, vec![file_id], language, true).await?.into_iter().next().ok_or("Steam didn't find this item")?;
    if d.result() != 1 {
        return Err(match d.result() {
            9 => "This item doesn't exist or was removed.".to_string(),
            15 => "This item is private or friends-only.".to_string(),
            r => format!("Steam couldn't show this item (error {r})"),
        });
    }
    let mut it = Item {
        entry: entry(&d),
        app_name: d.app_name().to_string(),
        description: d.file_description().to_string(),
        lifetime_subscriptions: d.lifetime_subscriptions() as u64,
        file_type: d.file_type(),
        subscribed: d.time_subscribed() > 0,
        banned: d.banned(),
        ..Default::default()
    };
    // The main preview first, then the extra pictures and videos.
    let mut previews: Vec<_> = d.previews.clone();
    previews.sort_by_key(|p| p.sortorder());
    if let Some(p) = &it.entry.preview {
        it.previews.push(Preview { url: Some(p.clone()), youtube: None });
    }
    for p in previews {
        let yt = valid_youtube_id(p.youtubevideoid());
        let url = valid_http_url(p.url());
        if yt.is_some() || url.is_some() {
            it.previews.push(Preview { url, youtube: yt });
        }
    }
    // Required items: one more lookup for their names.
    let mut children: Vec<_> = d.children.iter().filter(|c| c.file_type() == 0 || d.file_type() == COLLECTION).collect();
    children.sort_by_key(|c| c.sortorder());
    let ids: Vec<u64> = children.iter().map(|c| c.publishedfileid()).collect();
    if !ids.is_empty() {
        if let Ok(list) = details(conn, ids.clone(), language, false).await {
            let by_id: HashMap<u64, FileEntry> = list.iter().filter(|c| c.result() == 1).map(|c| (c.publishedfileid(), entry(c))).collect();
            it.required = ids.iter().filter_map(|i| by_id.get(i).cloned()).collect();
        }
    }
    // Change notes (Workshop items only; guides have none).
    if it.file_type == 0 {
        let req = CPublishedFileGetChangeHistoryRequest { publishedfileid: Some(file_id), total_only: Some(false), startindex: Some(0), count: Some(10), language: Some(language_id(language)) };
        if let Ok(r) = conn.call::<_, CPublishedFileGetChangeHistoryResponse>("PublishedFile.GetChangeHistory#1", &req).await {
            it.change_total = r.total();
            it.change_notes = r.changes.iter().map(|c| ChangeNote { time: c.timestamp() as u64, text: c.change_description().to_string() }).collect();
        }
    }
    if me != 0 {
        it.my_vote = votes(conn, &[file_id]).await.first().and_then(|v| v.1.vote);
    }
    Ok(it)
}

async fn achievements(conn: &Connection, steam_id: SteamId, app_id: AppId, language: &str) -> Result<Vec<model::Achievement>, String> {
    let schema: CPlayerGetGameAchievementsResponse = conn
        .call("Player.GetGameAchievements#1", &CPlayerGetGameAchievementsRequest { appid: Some(app_id), language: Some(language.to_string()), hash_only: Some(false) })
        .await
        .map_err(|e| e.to_string())?;
    let theirs: CPlayerGetUserAchievementsResponse = match conn.call("Player.GetUserAchievements#1", &CPlayerGetUserAchievementsRequest { steamid: Some(steam_id), appid: Some(app_id) }).await {
        Ok(r) => r,
        Err(net::Error::EResult(code, _)) if code == net::eresult::ACCESS_DENIED => return Err("private".into()),
        Err(e) => return Err(e.to_string()),
    };
    if theirs.achievements.is_empty() && !schema.achievements.is_empty() {
        // Steam answers with nothing at all when they don't own the game
        // or hide their game details.
        return Err("none".into());
    }
    let unlocked: HashMap<u32, u64> = theirs.achievements.iter().filter(|a| a.unlocked()).map(|a| (a.internal_key(), a.unlock_time() as u64)).collect();
    let image = |file: &str| if file.is_empty() { String::new() } else { format!("https://shared.akamai.steamstatic.com/community_assets/images/apps/{app_id}/{file}") };
    Ok(schema
        .achievements
        .iter()
        .filter(|a| !a.archived())
        .map(|a| model::Achievement {
            name: a.localized_name().to_string(),
            description: a.localized_desc().to_string(),
            icon: image(a.icon()),
            icon_gray: image(a.icon_gray()),
            hidden: a.hidden(),
            unlocked: unlocked.contains_key(&a.internal_key()),
            unlock_time: unlocked.get(&a.internal_key()).copied().unwrap_or(0),
            global_percent: a.player_percent_unlocked().parse().unwrap_or(0.0),
        })
        .collect())
}

async fn favorite(web: &Web, app_id: AppId, file_id: u64, add: bool) -> Result<(), String> {
    let what = if add { "favorite" } else { "unfavorite" };
    let r = web
        .http
        .post(format!("{COMMUNITY}/sharedfiles/{what}"))
        .header("Referer", format!("{COMMUNITY}/sharedfiles/filedetails/?id={file_id}"))
        .form(&[("id", file_id.to_string()), ("appid", app_id.to_string()), ("sessionid", web.session_id.clone())])
        .send()
        .await
        .map_err(|e| e.to_string())?;
    if r.status().is_success() { Ok(()) } else { Err(format!("Steam answered {}", r.status())) }
}

async fn file_comments(web: &Web, file_id: u64, creator: SteamId, start: u32) -> Result<model::Comments, String> {
    let v: serde_json::Value = web
        .http
        .get(format!("{COMMUNITY}/comment/PublishedFile_Public/render/{creator}/{file_id}/"))
        .query(&[("start", start.to_string()), ("count", "10".to_string())])
        .send()
        .await
        .map_err(|e| e.to_string())?
        .json()
        .await
        .map_err(|_| "Comments aren't available".to_string())?;
    if v.get("success").and_then(|s| s.as_bool()) != Some(true) {
        return Err(v.get("error").and_then(|e| e.as_str()).unwrap_or("Comments aren't available").to_string());
    }
    let html = v.get("comments_html").and_then(|h| h.as_str()).unwrap_or_default();
    let total = v.get("total_count").and_then(|n| n.as_u64().or_else(|| n.as_str()?.parse().ok())).unwrap_or(0) as u32;
    Ok(model::Comments { items: crate::social::parse_comments(html), total })
}

async fn news(app_id: AppId, count: u32) -> Result<Vec<News>, String> {
    let v: serde_json::Value = crate::http()
        .get("https://api.steampowered.com/ISteamNews/GetNewsForApp/v2/")
        .query(&[("appid", app_id.to_string()), ("count", count.to_string()), ("maxlength", "0".into()), ("format", "json".into())])
        .send()
        .await
        .map_err(|e| e.to_string())?
        .json()
        .await
        .map_err(|e| e.to_string())?;
    let items = v.pointer("/appnews/newsitems").and_then(|n| n.as_array()).cloned().unwrap_or_default();
    let s = |i: &serde_json::Value, k: &str| i.get(k).and_then(|x| x.as_str()).unwrap_or_default().to_string();
    Ok(items
        .iter()
        .map(|i| News {
            id: s(i, "gid"),
            title: s(i, "title"),
            url: s(i, "url"),
            author: s(i, "author"),
            contents: s(i, "contents").replace("{STEAM_CLAN_IMAGE}", "https://clan.akamai.steamstatic.com/images/"),
            feed: s(i, "feedlabel"),
            time: i.get("date").and_then(|d| d.as_u64()).unwrap_or(0),
            external: i.get("is_external_url").and_then(|d| d.as_bool()).unwrap_or(false),
        })
        .collect())
}

// ---------- HTML ----------

pub(crate) fn between<'a>(s: &'a str, start: &str, end: &str) -> Option<&'a str> {
    let a = s.find(start)? + start.len();
    let b = s[a..].find(end)? + a;
    Some(&s[a..b])
}

/// Decode the HTML entities Steam uses.
pub fn decode(s: &str) -> String {
    let mut out = s.replace("&quot;", "\"").replace("&#39;", "'").replace("&apos;", "'").replace("&lt;", "<").replace("&gt;", ">").replace("&nbsp;", " ");
    // Numeric entities (&#8217;).
    while let Some(i) = out.find("&#") {
        let Some(end) = out[i..].find(';').map(|e| e + i) else { break };
        let num = &out[i + 2..end];
        let c = if let Some(hex) = num.strip_prefix('x') { u32::from_str_radix(hex, 16).ok() } else { num.parse().ok() }.and_then(char::from_u32);
        match c {
            Some(c) if end - i < 10 => out.replace_range(i..=end, &c.to_string()),
            _ => break,
        }
    }
    out.replace("&amp;", "&")
}

/// Text with tags removed and whitespace tidied.
pub fn strip_tags(html: &str) -> String {
    let mut out = String::new();
    let mut in_tag = false;
    for c in html.chars() {
        match c {
            '<' => in_tag = true,
            '>' if in_tag => {
                in_tag = false;
                out.push(' ');
            }
            _ if !in_tag => out.push(c),
            _ => {}
        }
    }
    decode(&out).split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The inside of the element whose opening tag starts at `at`, matching
/// nested tags of the same name.
pub(crate) fn inner(s: &str, at: usize) -> Option<&str> {
    let rest = &s[at..];
    let name: String = rest.get(1..)?.chars().take_while(|c| c.is_ascii_alphanumeric()).collect();
    let body_start = at + rest.find('>')? + 1;
    let (open, close) = (format!("<{name}"), format!("</{name}>"));
    let mut depth = 1;
    let mut i = body_start;
    while depth > 0 {
        let next_close = s[i..].find(&close)? + i;
        // An opening tag only counts if the name ends there (`<div` not `<divider`).
        let next_open = s[i..next_close].match_indices(&open).map(|(p, _)| p + i).find(|p| s[p + open.len()..].starts_with([' ', '>', '\n', '\t', '/']));
        match next_open {
            Some(o) => {
                depth += 1;
                i = o + open.len();
            }
            None => {
                depth -= 1;
                if depth == 0 {
                    return Some(&s[body_start..next_close]);
                }
                i = next_close + close.len();
            }
        }
    }
    None
}

/// The inside of the first element with this exact opening text
/// (e.g. `<div class="subSectionDesc"`).
pub(crate) fn element<'a>(s: &'a str, open: &str) -> Option<&'a str> {
    inner(s, s.find(open)?)
}

pub fn parse_guide(body: &str) -> Result<Guide, String> {
    if !body.contains("class=\"guideTop\"") && !body.contains("guide subSections") {
        if body.contains("error_ctn") || body.contains("There was a problem accessing the item") {
            return Err("This guide is private, friends-only or was removed.".into());
        }
        return Err("Steam didn't send the guide".into());
    }
    let text = |open: &str| element(body, open).map(|h| decode(h.trim())).unwrap_or_default();
    let mut sections = Vec::new();
    if let Some(list) = element(body, "<div class=\"guide subSections\"") {
        let mut rest = list;
        while let Some(at) = rest.find("<div class=\"subSection detailBox\"") {
            let block = inner(rest, at).unwrap_or_default();
            let title = element(block, "<div class=\"subSectionTitle\"").map(strip_tags).unwrap_or_default();
            let html = element(block, "<div class=\"subSectionDesc\"").unwrap_or_default().trim().to_string();
            sections.push(Section { title, html });
            rest = &rest[at + 10..];
        }
    }
    Ok(Guide {
        title: strip_tags(&text("<div class=\"workshopItemTitle\"")),
        authors: strip_tags(&text("<div class=\"guideAuthors\"")).trim_start_matches("By ").to_string(),
        overview: element(body, "<div class=\"guideTopDescription\"").unwrap_or_default().trim().to_string(),
        sections,
    })
}

#[cfg(test)]
mod parse_topics_loop_tests {
    #[test]
    fn parse_topics_truncated_open_tag_does_not_hang() {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let html = concat!(
                r#"<div class="forum_topics">"#,
                r#"<div class="forum_topic " data-gidforumtopic="42">"#,
                r#"<a class="forum_topic_overlay" href="https://steamcommunity.com/app/10/discussions/0/42/"></a>"#,
                r#"<div class="forum_topic_name">Valid topic</div></div>"#,
                r#"<div class="forum_topic "#,
            );
            let _ = tx.send(super::parse_topics(html, 10));
        });
        let page = rx
            .recv_timeout(std::time::Duration::from_millis(200))
            .expect("parse_topics hung on truncated forum_topic tag")
            .unwrap();
        assert_eq!(page.topics.len(), 1);
        assert_eq!(page.topics[0].title, "Valid topic");
    }
}

/// The text of a field in the JSON that a page hands to its script, where
/// letters with accents are written as numbers.
fn json_text(body: &str, field: &str) -> Option<String> {
    let mark = format!("\"{field}\":");
    let at = body.find(&mark)? + mark.len();
    serde_json::Deserializer::from_str(&body[at..]).into_iter::<String>().next()?.ok().map(|s| decode(&s))
}

/// The number in Steam's "Showing 1-15 of 247" paging line.
fn paging_total(s: &str) -> Option<u64> {
    let span = between(s, "_pagetotal\">", "<")?;
    span.trim().replace([',', '.', ' '], "").parse().ok()
}

pub fn parse_topics(body: &str, app_id: AppId) -> Result<TopicPage, String> {
    if !body.contains("forum_topics") && !body.contains("forum_list") {
        if body.contains("is private") || body.contains("must be logged in") {
            return Err("This forum is private.".into());
        }
        return Err(if app_id == 0 { "There are no discussions here." } else { "This game has no discussions." }.into());
    }
    let base = if app_id == 0 { format!("{COMMUNITY}/") } else { format!("{COMMUNITY}/app/{app_id}/") };
    let mut forums = Vec::new();
    if let Some(list) = element(body, "<div class=\"rightbox forum_list\"") {
        for block in list.split("<div class=\"rightbox_list_option").skip(1) {
            let threads = between(block, "<div class=\"forum_list_postcount\">", "</div>").map(|n| n.trim().replace([',', '.', ' ', '\u{a0}'], "")).and_then(|n| n.parse().ok()).unwrap_or(0);
            let Some(href) = between(block, "href=\"", "\"") else { continue };
            if crate::market::validate_steam_url(href, "steamcommunity.com").is_err() {
                continue;
            }
            let path = match href.strip_prefix(&base) {
                Some(path) if path.contains(['?', '#']) => continue,
                Some(path) => path,
                None if href.starts_with("https://steamcommunity.com/workshop/discussions/") => href,
                None => continue,
            };
            let name = between(block, "\">", "</a>").map(strip_tags).unwrap_or_default();
            let name = block.find("<a ").and_then(|i| between(&block[i..], ">", "</a>")).map(strip_tags).unwrap_or(name);
            forums.push(Forum { name, path: path.to_string(), threads });
        }
    }
    let forum = json_text(body, "forum_display_name").unwrap_or_else(|| {
        // The forum page's breadcrumb as a fallback.
        between(body, "<div class=\"forum_breadcrumbs\">", "</div>").map(strip_tags).unwrap_or_default()
    });
    let topics = topics_in(body);
    let total = paging_total(body).unwrap_or(topics.len() as u64);
    Ok(TopicPage { game: game_name(body), forum, total, page_size: 15, topics, forums, new_topic: community_actions::parse_new_topic(body) })
}

/// The name of the game over its community pages.
fn game_name(body: &str) -> String {
    element(body, "<div class=\"apphub_AppName").map(strip_tags).unwrap_or_default()
}

/// The number after the award sign, or the one beside the replies.
fn count_in(html: Option<&str>) -> u32 {
    html.map(strip_tags).and_then(|n| n.replace([',', '.', ' ', '\u{a0}'], "").parse().ok()).unwrap_or(0)
}

/// The topics in a list of them.
pub(crate) fn topics_in(body: &str) -> Vec<Topic> {
    let mut topics = Vec::new();
    let mut rest = body;
    while let Some(at) = rest.find("class=\"forum_topic ") {
        let start = rest[..at].rfind("<div").unwrap_or(at);
        let Some(open_end) = rest[at..].find('>').map(|e| e + at) else { break };
        let open = &rest[start..open_end];
        let block = inner(rest, start).unwrap_or_default();
        rest = &rest[open_end..];
        if open.contains("forum_topic_mini") {
            continue;
        }
        let classes = between(open, "class=\"", "\"").unwrap_or_default();
        let Some(id) = between(open, "data-gidforumtopic=\"", "\"").and_then(|i| i.parse().ok()) else { continue };
        let url = between(block, "class=\"forum_topic_overlay\" href=\"", "\"").unwrap_or_default().to_string();
        let name_html = element(block, "<div class=\"forum_topic_name").unwrap_or_default();
        let name_html = match name_html.find("</span>") {
            Some(i) if name_html.contains("forum_topic_label") => &name_html[i + 7..],
            _ => name_html,
        };
        let tooltip = between(open, "data-tooltip-forum=\"", "\"").map(decode).unwrap_or_default();
        let preview = element(&tooltip, "<div class=\"topic_hover_text\"").map(strip_tags).unwrap_or_default();
        topics.push(Topic {
            id,
            title: strip_tags(name_html),
            author: element(block, "<div class=\"forum_topic_op\"").map(strip_tags).unwrap_or_default(),
            replies: count_in(element(block, "<div class=\"forum_topic_reply_count\"")),
            awards: count_in(element(block, "<div class=\"forum_topic_award_count\"")),
            last_post: between(block, "data-timestamp=\"", "\"").and_then(|t| t.parse().ok()).unwrap_or(0),
            pinned: classes.split_whitespace().any(|c| c == "sticky"),
            answered: block.contains("class=\"forum_topic_answer"),
            locked: classes.split_whitespace().any(|c| c == "locked"),
            preview,
            url,
        });
    }
    topics
}

fn post(block: &str, author_class: &str, content_open: &str) -> Post {
    let author_at = block.find(author_class).unwrap_or(0);
    let author_block = &block[author_at..];
    let account: u64 = between(author_block, "data-miniprofile=\"", "\"").and_then(|a| a.parse().ok()).unwrap_or(0);
    let name = between(author_block, ">", "</a>").map(strip_tags).unwrap_or_default();
    // The avatar is the image inside the profile link (after any frame).
    let avatar = block.find("Avatar").and_then(|i| {
        let rest = &block[i..];
        let link = rest.find("<a href=")?;
        let img = between(&rest[link..], "<img src=\"", "\"")?;
        valid_http_url(img)
    });
    Post {
        id: 0,
        author: if account > 0 { account + BASE_ID } else { 0 },
        name,
        avatar,
        time: between(block, "data-timestamp=\"", "\"").and_then(|t| t.parse().ok()).unwrap_or(0),
        html: element(block, content_open).unwrap_or_default().trim().to_string(),
        // With several kinds of awards the last number is their sum.
        awards: block.rsplit_once("class=\"community_award_count").and_then(|(_, n)| between(n, ">", "<")).and_then(|n| n.trim().replace(',', "").parse().ok()).unwrap_or(0),
        owns: block.contains("class=\"inlibrary\""),
        edited: element(block, "<div class=\"forum_audit\"").and_then(|a| Some((strip_tags(between(a, "class=\"hoverunderline\">", "</a>")?), between(a, "data-timestamp=\"", "\"")?.parse().ok()?))),
        raw: String::new(),
    }
}

pub fn parse_thread(body: &str) -> Result<Thread, String> {
    let Some(op_at) = body.find("class=\"forum_op ") else {
        if body.contains("is private") || body.contains("not available") {
            return Err("This discussion is private or was removed.".into());
        }
        return Err("Steam didn't send the discussion".into());
    };
    let op_start = body[..op_at].rfind("<div").unwrap_or(op_at);
    let op_block = inner(body, op_start).unwrap_or_default();
    let mut op = post(op_block, "forum_op_author", "<div class=\"content\"");
    op.id = between(op_block, "id=\"forum_op_", "\"").and_then(|i| i.parse().ok()).unwrap_or(0);
    // The texts as they were typed: that of the topic is the last thing its script gets.
    let script = body.split_once("InitializeForumTopic(").map_or("", |(_, rest)| rest.split("</script>").next().unwrap_or_default());
    let json = |text: &str| serde_json::Deserializer::from_str(text).into_iter::<serde_json::Value>().next()?.ok();
    let text = |v: &serde_json::Value| v.get("text").and_then(|t| t.as_str()).unwrap_or_default().to_string();
    op.raw = script.rfind("{\"author\"").and_then(|at| json(&script[at..])).as_ref().map(text).unwrap_or_default();
    let typed = body.split_once("\"comments_raw\":").and_then(|(_, rest)| json(rest)).unwrap_or_default();
    let title = element(op_block, "<div class=\"topic\"").map(strip_tags).unwrap_or_default();
    let json = between(body, "InitializeCommentThread(", "</script>").unwrap_or_default();
    let total = between(json, "\"total_count\":", ",").and_then(|n| n.trim().parse().ok()).unwrap_or(0);
    let page_size = between(json, "\"pagesize\":", ",").and_then(|n| n.trim().parse().ok()).unwrap_or(15);
    let forum = json_text(body, "forum_display_name").unwrap_or_default();
    let forum_url = between(body, "\"forum_url\":\"", "\"").map(|s| s.replace("\\/", "/")).unwrap_or_default();
    let can_reply = between(body, "\"can_reply\":", ",").map(|v| v.trim() == "1").unwrap_or(true);
    let mut posts = Vec::new();
    if let Some(list) = body.find("class=\"commentthread_comments\"").map(|i| &body[i..]) {
        let mut rest = list;
        while let Some(at) = rest.find("class=\"commentthread_comment ") {
            let start = rest[..at].rfind("<div").unwrap_or(at);
            let block = inner(rest, start).unwrap_or_default();
            let mut p = post(block, "commentthread_author_link", "<div class=\"commentthread_comment_text\"");
            p.id = between(&rest[start..], "id=\"comment_", "\"").and_then(|i| i.parse().ok()).unwrap_or(0);
            p.raw = typed.get(p.id.to_string()).map(text).unwrap_or_default();
            posts.push(p);
            rest = &rest[at + 10..];
        }
    }
    let more = body
        .split("forum_topic_mini")
        .skip(1)
        .filter_map(|block| {
            let link = &block[block.find("<a href=\"")?..];
            let url = between(link, "href=\"", "\"").and_then(valid_http_url)?;
            Some((strip_tags(between(link, ">", "</a>")?), count_in(element(block, "<div class=\"forum_topic_reply_count\"")), url))
        })
        .collect();
    let pinned = body.contains("forum_topic_pinned_notice");
    let locked = !can_reply || op_block.contains("forum_icon_Locked");
    let reply = (!locked).then(|| community_actions::reply_target(body)).flatten();
    Ok(Thread { game: game_name(body), title, forum, forum_url, op, posts, total, page_size, locked, pinned, more, reply })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marks_follow_what_steam_says_and_what_is_changed() {
        let mut state = crate::State::default();
        let mark = |state: &crate::State, id: u64| state.hub.marks.get(&id).copied().unwrap_or_default();
        state.apply(&Event::Hub(Response::Marks { marks: vec![(1, Mark { subscribed: Some(true), vote: Some(false), reported: false })] }));
        state.apply(&Event::WorkshopChanged { on: vec![2], off: vec![1] });
        state.apply(&Event::WorkshopSubscribed { file_id: 3, result: Err("busy".into()) });
        state.apply(&Event::Hub(Response::Voted { file_id: 1, up: true, result: Ok(()) }));
        assert_eq!(mark(&state, 1), Mark { subscribed: Some(false), vote: Some(true), reported: false });
        assert_eq!((mark(&state, 2).subscribed, mark(&state, 3).subscribed), (Some(true), None));
    }

    #[test]
    fn a_failed_answer_leaves_the_subscriptions_that_are_known() {
        let mut state = crate::State::default();
        let mut answer = |result| {
            state.apply(&Event::Subscriptions { app_id: 620, result });
            (state.subscriptions.get(&620).map(Vec::len), state.subscription_errors.get(&620).cloned())
        };
        assert_eq!(answer(Err("busy".into())), (None, Some("busy".into())));
        assert_eq!(answer(Ok(vec![Default::default()])), (Some(1), None));
        assert_eq!(answer(Err("busy".into())), (Some(1), Some("busy".into())));
    }

    #[test]
    fn reads_the_game_menu_of_someones_files() {
        // As on steamcommunity.com/profiles/<id>/screenshots/.
        let html = r#"<div role="button" class="option ellipsis" id="sharedfiles_filterselect_app_option_0" onclick="javascript:SelectSharedFilesContentFilter({ 'appid': '0' });">All games</div>
<div id="sharedfiles_filterselect_app_filterable">
<div role="button" class="option ellipsis" id="sharedfiles_filterselect_app_option_2" onclick="javascript:SelectSharedFilesContentFilter({ 'appid': '730' });">Counter-Strike 2</div>
<div role="button" class="option ellipsis" id="sharedfiles_filterselect_app_option_3" onclick="javascript:SelectSharedFilesContentFilter({ 'appid': '3489700' });">Stellar Blade™</div>
<div role="button" class="option ellipsis" id="sharedfiles_filterselect_app_option_4" onclick="javascript:SelectSharedFilesContentFilter({ 'appid': '1' });">Tom &amp; Jerry</div>
</div>"#;
        assert_eq!(
            parse_user_file_games(html),
            [(730, "Counter-Strike 2".to_string()), (3489700, "Stellar Blade™".to_string()), (1, "Tom & Jerry".to_string())]
        );
        assert!(parse_user_file_games("<html></html>").is_empty());
        assert_eq!(user_files_url(5, FileKind::Guides, "french"), "https://steamcommunity.com/profiles/5/myworkshopfiles/?l=french&section=guides");
        // Each filter is its own page in the cache.
        let a = user_files_key(5, FileKind::Screenshots, UserFilter::default(), 1);
        let b = user_files_key(5, FileKind::Screenshots, UserFilter { sort: UserSort::Oldest, ..Default::default() }, 1);
        assert_ne!(a, b);
    }

    const TOPICS: &str = r#"
<div class="rightbox forum_list"><div class="content">
  <div class="rightbox_list_header"><div class="forum_list_postcount">THREADS</div><div class="forum_list_name">SUB FORUMS</div></div>
  <div class="rightbox_list_option selected "><div class="rightbox_list_option_content">
    <div class="forum_list_postcount">50,411</div>
    <div class="forum_list_name"><a class="whiteLink" href="https://steamcommunity.com/app/413150/discussions/0/">General Discussions</a></div>
  </div></div>
  <div class="rightbox_list_option "><div class="rightbox_list_option_content">
    <div class="forum_list_postcount">1,203</div>
    <div class="forum_list_name"><a class="whiteLink" href="https://steamcommunity.com/app/413150/tradingforum/">Trading</a></div>
  </div></div>
  <div class="rightbox_list_option "><div class="rightbox_list_option_content">
    <div class="forum_list_postcount">7</div><a class="whiteLink" href="https://steamcommunity.com/workshop/discussions/18446744073709551615/?appid=413150">Workshop Discussions</a>
  </div></div>
</div></div>
<script>InitializeForum({"forum_display_name":"General Discussions"})</script>
<div class="forum_paging_summary ellipsis">Showing <span id="x_pagestart">1</span>-<span id="x_pageend">15</span> of <span id="x_pagetotal">247</span> active topics</div>
<div id="forum_General_topics" class="forum_topics">
<div role="button" class="forum_topic  unread locked sticky" id="forum_General_1"  data-gidforumtopic="582806854239890446" data-tooltip-forum="&lt;div class=&quot;topic_hover_text&quot;&gt; Welcome to Stardew Valley! &lt;/div&gt;">
  <a class="forum_topic_overlay" href="https://steamcommunity.com/app/413150/discussions/0/582806854239890446/"></a>
  <div class="forum_topic_details "><div class="forum_topic_reply_count"><img src="x.png"> 0</div>
    <div class="forum_topic_lastpost" title="t" data-timestamp="1788104417">Aug 30</div></div>
  <div class="forum_topic_icon"><img src="lock.png"></div>
  <div class="forum_topic_name "><span class="forum_topic_label sticky_label">PINNED:</span> Community Guidelines</div>
  <div class="forum_topic_op">ChrillBill</div>
</div>
<div role="button" class="forum_topic  unread" id="forum_General_2" data-gidforumtopic="564798618066955213" data-tooltip-forum="">
  <a class="forum_topic_overlay" href="https://steamcommunity.com/app/413150/discussions/0/564798618066955213/"></a>
  <div class="forum_topic_details "><div class="forum_topic_reply_count"><img src="x.png"> 2</div>
    <div class="forum_topic_lastpost" data-timestamp="1794078381">49 minutes ago</div></div>
  <div class="forum_topic_name ">how do i delete old tools?</div>
  <div class="forum_topic_op">someone</div>
</div>
</div>"#;

    #[test]
    fn reads_forum_pages() {
        let p = parse_topics(TOPICS, 413150).unwrap();
        assert_eq!(p.total, 247);
        assert_eq!(p.forum, "General Discussions");
        assert_eq!(p.forums, vec![
            Forum { name: "General Discussions".into(), path: "discussions/0/".into(), threads: 50411 },
            Forum { name: "Trading".into(), path: "tradingforum/".into(), threads: 1203 },
            Forum { name: "Workshop Discussions".into(), path: "https://steamcommunity.com/workshop/discussions/18446744073709551615/?appid=413150".into(), threads: 7 },
        ]);
        assert_eq!(p.topics.len(), 2);
        let t = &p.topics[0];
        assert_eq!((t.id, t.title.as_str(), t.author.as_str(), t.replies), (582806854239890446, "Community Guidelines", "ChrillBill", 0));
        assert!(t.pinned && t.locked);
        assert_eq!(t.preview, "Welcome to Stardew Valley!");
        assert_eq!(p.topics[1].replies, 2);
        assert_eq!(p.topics[1].last_post, 1794078381);
        assert!(p.topics[1].url.ends_with("/564798618066955213/"));
    }

    const THREAD: &str = r#"
<div data-panel="x" class="forum_op " id="forum_op_564798618066955213">
  <div class="forum_op_header commentthread_comment_author">
    <div class="forum_op_avatar playerAvatar online">
      <div class="profile_avatar_frame"><img src="https://frame.png"></div>
      <a href="https://steamcommunity.com/profiles/76561197960265731"><img src="https://avatars.example/op.jpg" data-miniprofile="3"></a>
    </div>
    <div class="authorline"><a class="hoverunderline forum_op_author " href="x" data-miniprofile="3">Asker<span class="forum_author_action_pulldown"></span></a>
    <div class="date commentthread_comment_timestamp" data-timestamp="1794053854">7 hours ago</div></div>
  </div>
  <div class="topic" id="forum_op_topic_564798618066955213">how do i delete old tools?</div>
  <div class="content" id="forum_op_content_564798618066955213">I have <b>too many</b><div class="bb_h1">tools</div> help</div>
  <div class="forum_op_footer"><div></div></div>
</div>
<script>InitializeForumTopic( {"forum_display_name":"General Discussions","forum_url":"https:\/\/steamcommunity.com\/app\/413150\/discussions\/0\/","permissions":{"can_reply":1,"can_post":1}}, "https:\/\/steamcommunity.com\/forum\/1\/General\/",
	"564798618066955213", {"author":"Asker","text":"I have [b]too many[\/b]\n[h1]tools[\/h1] \u00e0 vendre"} );</script>
<script>$J( function() { InitializeCommentThread( "ForumTopic", "x", {"feature":"48","feature2":"564798618066955213","owner":"103582791429521412","total_count":2,"start":0,"pagesize":15,"has_upvoted":0,"comments_raw":{"564798618066956854":{"text":"Put the old one &amp; more","author":"Aluvard"}}}); } );</script>
<div class="commentthread_comments" id="x_posts">
  <div data-panel="y" class="commentthread_comment responsive_body_text   " id="comment_564798618066956854" style="">
    <div class="commentthread_comment_content"><div class="commentthread_comment_author">
      <div class="commentthread_comment_avatar playerAvatar offline"><a href="https://steamcommunity.com/profiles/76561197960265732" data-miniprofile="4"><img src="https://avatars.example/a.jpg" srcset="x"></a></div>
      <div class="author_name_group"><a class="hoverunderline commentthread_author_link " href="x" data-miniprofile="4"><bdi>Aluvard<span class="forum_author_action_pulldown"></span></bdi></a>
      <div class="commentthread_comment_timestamp" data-timestamp="1794055275">7 hours ago</div></div></div>
      <div class="commentthread_comment_text" id="comment_content_564798618066956854">Put the old one in a <div class="bb_blockquote">quote</div> chest.</div>
    </div>
  </div>
  <div data-panel="y" class="commentthread_comment responsive_body_text   " id="comment_2">
    <div class="commentthread_comment_author"><a class="hoverunderline commentthread_author_link " data-miniprofile="1"><bdi>Two</bdi></a></div>
    <div class="commentthread_comment_text" id="comment_content_2">Second</div>
  </div>
</div>"#;

    #[test]
    fn the_forums_of_a_group_have_their_whole_path() {
        let page = r##"<script>InitializeForum( "General_2000_3", {"owner":"2000","forum_display_name":"Feedback"}, 'https://steamcommunity.com/forum/2000/General/' );</script>
<div class="rightbox forum_list"><div class="rightbox_list_option">
<a href="https://steamcommunity.com/groups/nightowls/discussions/3/">Feedback</a><div class="forum_list_postcount">1,207</div></div>
<div class="rightbox_list_option"><a href="https://steamcommunity.com/groups/nightowls/eventcomments/">Events &amp; Announcements</a><div class="forum_list_postcount">4</div></div></div>
<div class="forum_topics"><div class="forum_topic sticky" data-gidforumtopic="42">
<a class="forum_topic_overlay" href="https://steamcommunity.com/groups/nightowls/discussions/3/42/"></a>
<div class="forum_topic_name">Read this first</div><div class="forum_topic_op">Ferris</div>
<div class="forum_topic_reply_count">5</div></div></div>"##;
        let p = parse_topics(page, 0).unwrap();
        assert_eq!(p.forum, "Feedback");
        let forum = |name: &str, path: &str, threads| Forum { name: name.into(), path: path.into(), threads };
        assert_eq!(p.forums, [forum("Feedback", "groups/nightowls/discussions/3/", 1207), forum("Events & Announcements", "groups/nightowls/eventcomments/", 4)]);
        // The path leads back to the page it came from.
        assert_eq!(topics_url(0, &p.forums[0].path, 2, "french").unwrap(), "https://steamcommunity.com/groups/nightowls/discussions/3/?fp=2&l=french");
        assert_eq!((p.topics[0].title.as_str(), p.topics[0].pinned, p.topics[0].replies), ("Read this first", true, 5));
        assert_eq!(parse_topics("<html></html>", 0).unwrap_err(), "There are no discussions here.");
    }

    #[test]
    fn reads_threads() {
        let t = parse_thread(THREAD).unwrap();
        assert_eq!(t.title, "how do i delete old tools?");
        assert_eq!(t.forum, "General Discussions");
        assert_eq!(t.forum_url, "https://steamcommunity.com/app/413150/discussions/0/");
        assert_eq!((t.total, t.page_size), (2, 15));
        assert_eq!(t.op.name, "Asker");
        assert_eq!(t.op.author, 76561197960265731);
        assert_eq!(t.op.avatar.as_deref(), Some("https://avatars.example/op.jpg"));
        assert_eq!(t.op.html, "I have <b>too many</b><div class=\"bb_h1\">tools</div> help");
        assert_eq!(t.posts.len(), 2);
        assert_eq!(t.posts[0].name, "Aluvard");
        assert_eq!(t.posts[0].id, 564798618066956854);
        assert_eq!(t.posts[0].time, 1794055275);
        assert!(t.posts[0].html.ends_with("chest."), "{}", t.posts[0].html);
        assert_eq!(t.posts[1].html, "Second");
        assert!(!t.locked);
        // What was typed, letter for letter, where the page has it.
        assert_eq!(t.op.raw, "I have [b]too many[/b]\n[h1]tools[/h1] à vendre");
        assert_eq!([&t.posts[0].raw, &t.posts[1].raw], ["Put the old one &amp; more", ""]);
        assert_eq!(t.reply.unwrap().topic, "564798618066955213");
        let closed = parse_thread(&THREAD.replace("\"can_reply\":1", "\"can_reply\":0")).unwrap();
        assert!(closed.locked && closed.reply.is_none());
    }

    #[test]
    fn a_new_place_in_a_group_makes_its_pages_old() {
        let mut c = Cache::default();
        let group = |id, url: &str| Ok(Group { id, url: url.into(), ..Default::default() });
        for (key, result) in [("7", group(7, "Owls")), ("owls", group(7, "Owls")), ("bakers", group(8, "Bakers")), ("gone", Err("private".into()))] {
            c.apply(&Response::Group { key: key.into(), result });
        }
        for name in ["owls", "bakers", "unknown"] {
            c.apply(&Response::Topics { key: topics_key(0, &format!("groups/{name}/discussions/"), 1), result: Ok(Default::default()) });
            c.apply(&Response::Thread { key: thread_key(&format!("{COMMUNITY}/groups/{name}/discussions/0/1/"), 1), result: Ok(Default::default()) });
            c.apply(&Response::GroupMembers { key: members_key(name, 1, ""), result: Ok(Default::default()) });
        }
        c.apply(&Response::Topics { key: topics_key(620, "", 1), result: Ok(Default::default()) });
        c.place_changed(&[7].into());
        let sorted = |mut keys: Vec<String>| {
            keys.sort();
            keys
        };
        assert_eq!(sorted(c.groups.iter().map(|(k, _)| k.clone()).collect()), ["bakers"]);
        assert_eq!(sorted(c.topics.iter().map(|(k, _)| k.clone()).collect()), ["0/groups/bakers/discussions/#1", "620/#1"]);
        assert_eq!(c.threads.iter().map(|(k, _)| k.as_str()).collect::<Vec<_>>(), [format!("{COMMUNITY}/groups/bakers/discussions/0/1/#1")]);
        assert_eq!(c.group_members.iter().count(), 1);
    }

    #[test]
    fn what_was_posted_is_read_again_and_counted() {
        let mut c = Cache::default();
        let (a, b) = ("https://steamcommunity.com/app/1/discussions/0/2/", "https://steamcommunity.com/app/1/discussions/0/22/");
        let fill = |c: &mut Cache| {
            for (url, page) in [(a, 1), (a, 2), (b, 1)] {
                c.apply(&Response::Thread { key: thread_key(url, page), result: Ok(Thread::default()) });
            }
            c.apply(&Response::Topics { key: topics_key(1, "", 1), result: Ok(TopicPage::default()) });
            for group in [7, 8] {
                c.apply(&Response::GroupComments { group, start: 0, count: 6, result: Ok(Default::default()) });
            }
        };
        fill(&mut c);
        // A refusal changes no page.
        c.apply(&Response::Posted { to: a.into(), result: Err("Closed".into()) });
        assert_eq!((c.threads.iter().count(), c.posted[a].clone()), (3, (1, Err("Closed".into()))));
        c.apply(&Response::Posted { to: a.into(), result: Ok(String::new()) });
        assert_eq!(c.threads.iter().map(|(k, _)| k.as_str()).collect::<Vec<_>>(), [thread_key(b, 1)]);
        assert!(!c.topics.contains_key(&topics_key(1, "", 1)));
        assert_eq!((c.group_comments.iter().count(), c.posted[a].0), (2, 2));
        c.apply(&Response::Posted { to: comments_key(7), result: Ok(String::new()) });
        assert_eq!(c.group_comments.iter().map(|(k, _)| k.0).collect::<Vec<_>>(), [8]);
        // It may stand there or not: only the page can tell.
        fill(&mut c);
        c.apply(&Response::Posted { to: a.into(), result: Err(community_actions::UNSURE.into()) });
        assert_eq!((c.threads.iter().count(), c.topics.iter().count(), c.posted[a].0), (1, 0, 3));
    }

    #[test]
    fn reads_guides() {
        let page = r#"<div class="guideTop"><div class="workshopItemTitle">How to farm</div><div class="guideAuthors">By Ferris</div>
<div class="guideTopDescription" id="highlightContent">The basics &amp; more</div></div>
<div class="guide subSections">
  <div class="subSection detailBox" id="1"><div class="subSectionTitle">Getting started	</div><div class="subSectionDesc">Plant <b>seeds</b>.<div class="bb_h2">Water</div></div></div>
  <div style="clear: both"></div>
  <div class="subSection detailBox" id="2"><div class="subSectionTitle">Selling</div><div class="subSectionDesc"><img src="https://img/1.png"></div></div>
</div>"#;
        let g = parse_guide(page).unwrap();
        assert_eq!(g.title, "How to farm");
        assert_eq!(g.authors, "Ferris");
        assert_eq!(g.overview, "The basics &amp; more");
        assert_eq!(g.sections.len(), 2);
        assert_eq!(g.sections[0].title, "Getting started");
        assert_eq!(g.sections[0].html, "Plant <b>seeds</b>.<div class=\"bb_h2\">Water</div>");
        assert_eq!(g.sections[1].html, "<img src=\"https://img/1.png\">");
    }

    #[test]
    fn reads_the_name_of_a_forum_in_any_language() {
        assert_eq!(json_text(r#"InitializeForum({"forum_display_name":"Discussions g\u00e9n\u00e9rales \/ &amp; more","x":1})"#, "forum_display_name").as_deref(), Some("Discussions g\u{e9}n\u{e9}rales / & more"));
        assert_eq!(json_text("{}", "forum_display_name"), None);
    }

    #[test]
    fn decodes_entities() {
        assert_eq!(decode("Tom&#39;s &amp; Jerry&#8217;s &lt;3"), "Tom's & Jerry\u{2019}s <3");
        assert_eq!(strip_tags("<b>a</b>   b\n<br>c"), "a b c");
    }

    #[test]
    fn star_rating() {
        assert_eq!(stars(1, 0), None);
        assert_eq!(stars(100, 0), Some(5));
        assert_eq!(stars(50, 50), Some(3));
        assert_eq!(stars(1, 99), Some(1));
    }

    #[test]
    fn rejects_non_http_avatar_and_media_urls() {
        let bad = post(
            r#"<div class="Avatar"><a href="https://steamcommunity.com/profiles/1"><img src="http:file://attacker/share/a.png"></a></div>"#,
            "commentthread_comment_author",
            "<div class=\"commentthread_comment_text\"",
        );
        assert_eq!(bad.avatar, None);

        let details = PublishedFileDetails {
            preview_url: Some("file://attacker/share/a.png".into()),
            image_url: Some("javascript:alert(1)".into()),
            file_type: Some(5),
            file_url: Some("http:file://attacker/share/b.png".into()),
            youtubevideoid: Some("bad&list=evil".into()),
            ..Default::default()
        };
        let e = entry(&details);
        assert_eq!(e.preview, None);
        assert_eq!(e.image, None);
        assert_eq!(e.youtube, None);
    }
}

/// `HUB_HTML=<folder with forums.html, thread.html, guide.html> cargo test -p client real_pages -- --ignored --nocapture`
#[cfg(test)]
#[test]
#[ignore]
fn real_pages() {
    let dir = std::env::var("HUB_HTML").expect("HUB_HTML");
    let read = |f: &str| std::fs::read_to_string(format!("{dir}/{f}")).unwrap();
    let p = parse_topics(&read("forums.html"), 413150).unwrap();
    println!("forum {:?} total {} forums {:?}", p.forum, p.total, p.forums);
    for t in p.topics.iter().take(4) {
        println!("  {:?} by {} replies {} pinned {} locked {} at {} | {:.60}", t.title, t.author, t.replies, t.pinned, t.locked, t.last_post, t.preview);
    }
    let t = parse_thread(&read("thread.html")).unwrap();
    println!("thread {:?} in {:?} total {} op {:?} {:?} posts {}", t.title, t.forum, t.total, t.op.name, t.op.avatar, t.posts.len());
    for p in &t.posts {
        println!("  {} {} {:?} {:?}", p.id, p.name, p.avatar, p.html);
    }
    let g = parse_guide(&read("guide.html")).unwrap();
    println!("guide {:?} by {:?} sections {}", g.title, g.authors, g.sections.len());
    for s in g.sections.iter().take(3) {
        println!("  {:?}: {:.100}", s.title, s.html);
    }
}

#[cfg(test)]
mod url_tests {
    use super::*;

    #[test]
    fn rejects_host_and_traversal_bypasses_and_encodes_query() {
        for bad in [
            "https://steamcommunity.com.evil.tld/app/440/discussions/0/1/",
            "https://user@steamcommunity.com/app/440/discussions/0/1/",
            "http://steamcommunity.com/app/440/discussions/0/1/",
            "https://steamcommunity.com/app/440/%2e%2e/market/",
            "https://steamcommunity.com/app/440/../market/",
        ] {
            assert!(thread_url(bad, 1, "english").is_err(), "thread_url must reject {bad}");
        }
        assert!(topics_url(440, "%2e%2e/market/", 1, "english").is_err());
        assert!(topics_url(440, "../market/", 1, "english").is_err());
        assert!(topics_url(440, "discussions/#frag", 1, "english").is_err());

        let g = guide_url(123, "english&evil=1");
        assert!(!g.contains("&evil=1"), "language must be percent-encoded: {g}");
        let t = thread_url("https://steamcommunity.com/app/440/discussions/0/1/", 2, "english&evil=1").unwrap();
        assert!(!t.contains("&evil=1"), "language must be percent-encoded: {t}");
        let top = topics_url(440, "discussions/0/", 1, "english&evil=1").unwrap();
        assert!(!top.contains("&evil=1"), "language must be percent-encoded: {top}");
    }
}
