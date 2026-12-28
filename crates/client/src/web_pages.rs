//! Pages of steamcommunity.com that Aurora draws itself and that no service of
//! Steam's connection answers: the front of the Workshop and of the
//! discussions, a game's Workshop, and the Community Market. Everything here
//! only reads.
//!
//! The newer pages carry the data they are built from as JSON (see
//! [`answers`]), the older ones are read from their HTML.

use crate::hub::{FileEntry, Topic, between, decode, element, strip_tags};
use crate::market::Web;
use model::AppId;
use serde_json::Value;

mod market;
pub use market::{Book, Facet, Found, Front, Good, ItemPage, Listing, MarketGame, Offer, Query, Stall, Variant};

const COMMUNITY: &str = "https://steamcommunity.com";

/// What to ask for. Send it as [`crate::Command::WebPage`]; the answer comes
/// back as [`crate::Event::WebPage`] and lands in [`Cache`] under [`Request::key`].
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Request {
    /// A page of a game's guides. `sort`: `home`, `trend`, `toprated` or `mostrecent`.
    Guides { app_id: AppId, sort: String, tags: Vec<String>, search: String, page: u32, language: String },
    /// What stands over a game's hub: who plays, and the game itself.
    HubHead { app_id: AppId, language: String },
    /// The Workshops of all games, eight at a time, and Steam's news about them.
    Workshops { sort: ShopSort, page: u32, language: String },
    /// Workshops whose game has these words in its name.
    FindWorkshops { text: String, language: String },
    /// The front page of a game's Workshop.
    WorkshopHome { app_id: AppId, language: String },
    /// A page of a game's Workshop items.
    WorkshopItems(ItemQuery),
    /// Steam's own forums.
    Forums { language: String },
    /// Forums of games with their newest topics. `list` is Steam's name for one
    /// ("popular", "recent"); with `text`, the games that have these words in their name.
    GameForums { list: &'static str, text: String, language: String },
    MarketFront { language: String },
    MarketSearch(Query),
    /// An item of the market: its prices, its offers and what it is.
    MarketItem { app_id: AppId, name: String, language: String },
    /// Offers of an item, from the one at `start` on.
    MarketOffers { of: Stall, start: u32, language: String },
}

#[derive(Debug, Clone)]
pub enum Page {
    Guides(Guides),
    HubHead(HubHead),
    Workshops(Shops),
    FoundWorkshops(Vec<Shop>),
    WorkshopHome(Box<Home>),
    WorkshopItems(Items),
    Forums(ForumIndex),
    GameForums(Vec<GameForum>),
    MarketFront(Front),
    MarketSearch(Found),
    MarketItem(Box<ItemPage>),
    MarketOffers(Listing),
}

#[derive(Debug, Clone)]
pub struct Response {
    pub key: String,
    pub result: Result<Page, String>,
}

impl Request {
    pub fn key(&self) -> String {
        format!("{self:?}")
    }

    /// A list of the account's own. To somebody signed out Steam sends the
    /// list of everybody instead, without a word.
    fn of_account(&self) -> bool {
        match self {
            Request::WorkshopItems(q) => !q.mine.is_empty(),
            Request::Workshops { sort, .. } => matches!(sort, ShopSort::RecentlyPlayed | ShopSort::Owned | ShopSort::RecentlyVisited),
            Request::GameForums { list, text, .. } => *list != "popular" && text.trim().is_empty(),
            _ => false,
        }
    }
}

/// The answers so far.
#[derive(Debug, Clone, Default)]
pub struct Cache(crate::read_cache::ReadCache<String, Result<Page, String>, 48>);

impl Cache {
    pub fn apply(&mut self, r: &Response) {
        self.0.insert(r.key.clone(), r.result.clone());
    }

    pub fn get(&self, request: &Request) -> Option<Result<&Page, &String>> {
        self.0.get(&request.key()).map(|r| r.as_ref())
    }
}

/// The head of a game's hub.
#[derive(Debug, Clone, Default)]
pub struct HubHead {
    /// The first posts, in the order the page has them.
    pub posts: Vec<crate::feed::Post>,
    pub name: String,
    /// Playing now and in the group chat, as Steam writes the numbers.
    pub playing: String,
    pub chatting: String,
    pub picture: Option<String>,
    pub text: String,
    /// "-70%", the price before and now. Empty where there is none.
    pub discount: String,
    pub before: String,
    pub price: String,
}

#[derive(Debug, Clone, Default)]
pub struct Guides {
    /// The name of the game.
    pub game: String,
    /// The categories with guides: the tag, its name, how many.
    pub categories: Vec<(String, String, u64)>,
    pub guides: Vec<Shared>,
    pub total: u64,
}

/// Guides on a page of the list, except on its front.
pub const GUIDES: u32 = 30;

/// The orders of the list of Workshops.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ShopSort {
    #[default]
    MostRecent,
    Alphabetical,
    /// Games the account has played lately, and all it owns.
    RecentlyPlayed,
    Owned,
    /// Workshops the account has looked at.
    RecentlyVisited,
}

impl ShopSort {
    pub const ALL: [ShopSort; 5] = [ShopSort::MostRecent, ShopSort::Alphabetical, ShopSort::RecentlyPlayed, ShopSort::Owned, ShopSort::RecentlyVisited];

    fn name(self) -> &'static str {
        match self {
            ShopSort::MostRecent => "MostRecent",
            ShopSort::Alphabetical => "Alphabetical",
            ShopSort::RecentlyPlayed => "PlayedMostRecently",
            ShopSort::Owned => "MyApps",
            ShopSort::RecentlyVisited => "RecentlyVisited",
        }
    }
}

/// A game's Workshop in the list of all.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Shop {
    pub app_id: AppId,
    pub name: String,
    /// One of its items, and the wide picture of the game.
    pub item: Option<String>,
    pub logo: Option<String>,
    pub items: u64,
    pub new: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Announcement {
    pub title: String,
    pub url: String,
    pub when: String,
    pub author: String,
    /// Steam's HTML.
    pub html: String,
    pub comments: u32,
}

#[derive(Debug, Clone, Default)]
pub struct Shops {
    pub shops: Vec<Shop>,
    pub total: u64,
    /// Only on the first page.
    pub news: Vec<Announcement>,
}

/// Workshops on a page of the list.
pub const SHOPS: u32 = 8;

/// A shared file with what a list shows of it.
#[derive(Debug, Clone, Default)]
pub struct Shared {
    pub entry: FileEntry,
    pub author: String,
    /// 1 to 5, `None` while too few people have voted.
    pub stars: Option<u8>,
    pub votes: u32,
}

/// Tags that a game's Workshop puts together, each with its number of items.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Tags {
    pub name: String,
    /// Only one can be chosen.
    pub single: bool,
    /// The tag, its name, how many items have it (0: not known).
    pub tags: Vec<(String, String, u64)>,
}

/// A game's Workshop, as its front page and its lists have it.
#[derive(Debug, Clone, Default)]
pub struct About {
    pub name: String,
    pub title: String,
    pub text: String,
    pub picture: Option<String>,
    pub more: String,
    /// Its items can be subscribed to from a list, and sorted by how much they
    /// are played.
    pub from_lists: bool,
    pub played: bool,
    pub tags: Vec<Tags>,
    /// Add-ons that items need, their names and how many items need each. Only
    /// the front page has the names.
    pub needs: Vec<(AppId, String, u64)>,
}

#[derive(Debug, Clone, Default)]
pub struct Home {
    pub about: About,
    /// Popular in the last week, in the last three months, most subscribed,
    /// updated last, the newest, and what others need most.
    pub week: Vec<Shared>,
    pub popular: Vec<Shared>,
    pub subscribed: Vec<Shared>,
    pub updated: Vec<Shared>,
    pub newest: Vec<Shared>,
    pub required: Vec<Shared>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
pub struct ItemQuery {
    pub app_id: AppId,
    /// `trend`, `toprated`, `mostrecent`, `lastupdated`, `totaluniquesubscribers`,
    /// `playtime_trend`, and `textsearch` for how well an item fits the words.
    pub sort: String,
    /// For the orders with `trend` in their name: how many days back.
    pub days: u32,
    pub search: String,
    /// `readytouseitems` or `collections`.
    pub section: String,
    /// `mysubscriptions`, `myfavorites`…, for the account's own lists.
    pub mine: String,
    pub with: Vec<String>,
    pub without: Vec<String>,
    pub page: u32,
    pub language: String,
}

#[derive(Debug, Clone, Default)]
pub struct Items {
    pub about: About,
    pub items: Vec<Shared>,
    pub total: u64,
    pub pages: u32,
}

/// A forum of Steam itself, or of one of its features.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ForumLine {
    pub name: String,
    pub url: String,
    pub picture: Option<String>,
    pub last_post: u64,
    pub topics: u64,
}

#[derive(Debug, Clone, Default)]
pub struct ForumIndex {
    pub steam: Vec<ForumLine>,
    pub features: Vec<ForumLine>,
    /// The third tab of the page.
    pub tools: Vec<ForumLine>,
}

#[derive(Debug, Clone, Default)]
pub struct GameForum {
    pub app_id: AppId,
    pub name: String,
    pub picture: Option<String>,
    pub topics: u64,
    pub newest: Vec<Topic>,
}

/// Run one request with the account's web session, or without one.
pub async fn handle(web: std::sync::Arc<Web>, req: Request) -> Response {
    let key = req.key();
    let result = load(&web, req).await;
    if let Err(e) = &result {
        tracing::warn!("community page: {e}");
    }
    Response { key, result }
}

async fn load(web: &Web, req: Request) -> Result<Page, String> {
    if web.me == 0 && req.of_account() {
        return Err("Couldn't sign in to Steam Community to read this list".into());
    }
    let url = |path: &str, args: &[(&str, &str)]| -> Result<String, String> { reqwest::Url::parse_with_params(&format!("{COMMUNITY}/{path}"), args).map(String::from).map_err(|e| e.to_string()) };
    let get = async |path: &str, args: &[(&str, &str)]| crate::market::page(web, &url(path, args)?).await;
    match req {
        Request::Guides { app_id, sort, tags, search, page, language } => {
            let page = page.max(1).to_string();
            let mut args = vec![("l", language.as_str()), ("browsesort", &sort), ("browsefilter", &sort), ("p", &page)];
            if !search.is_empty() {
                args.push(("searchText", &search));
            }
            args.extend(tags.iter().map(|t| ("requiredtags[]", t.as_str())));
            Ok(Page::Guides(parse_guides(&get(&format!("app/{app_id}/guides/"), &args).await?, app_id)))
        }
        Request::HubHead { app_id, language } => Ok(Page::HubHead(parse_hub_head(&get(&format!("app/{app_id}/"), &[("l", &language)]).await?))),
        Request::Workshops { sort, page, language } => {
            let start = ((page.max(1) - 1) * SHOPS).to_string();
            let body = get("sharedfiles/ajaxgetworkshops/render/", &[("query", sort.name()), ("start", &start), ("count", &SHOPS.to_string()), ("l", &language)]).await?;
            let v: Value = serde_json::from_str(&body).map_err(|e| e.to_string())?;
            let mut shops = Shops { shops: parse_shops(&text(&v, "results_html")), total: number(&v, "total_count"), ..Default::default() };
            if page <= 1 {
                shops.news = parse_announcements(&get("workshop/", &[("l", &language)]).await.unwrap_or_default());
            }
            Ok(Page::Workshops(shops))
        }
        Request::FindWorkshops { text: words, language } => {
            let v: Value = serde_json::from_str(&get("workshop/ajaxfindworkshops/", &[("searchText", words.trim()), ("l", &language)]).await?).map_err(|e| e.to_string())?;
            let shop = |v: &Value| Shop { app_id: number(v, "appid") as AppId, name: text(v, "name"), logo: web_picture(&text(v, "logo")), item: web_picture(&text(v, "icon")), ..Default::default() };
            Ok(Page::FoundWorkshops(rows(&v).iter().map(shop).collect()))
        }
        Request::WorkshopHome { app_id, language } => {
            let body = get(&format!("app/{app_id}/workshop/"), &[("l", &language)]).await?;
            let mut home = read_home(&answers(&body)?, app_id)?;
            name_apps(&mut home.about.needs, &language).await;
            Ok(Page::WorkshopHome(Box::new(home)))
        }
        Request::WorkshopItems(q) => {
            let (app, page, days) = (q.app_id.to_string(), q.page.max(1).to_string(), q.days.to_string());
            let mut args = vec![("appid", app.as_str()), ("browsesort", &q.sort), ("section", &q.section), ("p", &page), ("l", &q.language)];
            if q.sort.ends_with("trend") && q.days > 0 {
                args.push(("days", &days));
            }
            if !q.search.is_empty() {
                args.push(("searchtext", &q.search));
            }
            if !q.mine.is_empty() {
                args.push(("browsefilter", &q.mine));
            }
            args.extend(q.with.iter().map(|t| ("requiredtags[]", t.as_str())));
            args.extend(q.without.iter().map(|t| ("excludedtags[]", t.as_str())));
            let body = get("workshop/browse/", &args).await?;
            read_items(&answers(&body)?, q.app_id).map(Page::WorkshopItems)
        }
        Request::Forums { language } => parse_forums(&get("discussions/", &[("l", &language)]).await?).map(Page::Forums),
        Request::GameForums { list, text: words, language } if words.trim().is_empty() => {
            Ok(Page::GameForums(parse_game_forums(&get("discussions/games/", &[("results", "1"), ("type", list), ("l", &language)]).await?)))
        }
        Request::GameForums { text: words, language, .. } => {
            let v: Value = serde_json::from_str(&get(&format!("actions/SearchApps/{}", crate::market::encode(words.trim())), &[("l", &language)]).await?).map_err(|e| e.to_string())?;
            let game = |v: &Value| GameForum { app_id: number(v, "appid") as AppId, name: text(v, "name"), picture: web_picture(&text(v, "logo")), ..Default::default() };
            Ok(Page::GameForums(rows(&v).iter().map(game).filter(|g| g.app_id != 0).collect()))
        }
        Request::MarketFront { language } => market::read_front(&answers(&get("market/", &[("l", &language)]).await?)?).map(Page::MarketFront),
        Request::MarketSearch(q) => market::search(web, &q).await.map(Page::MarketSearch),
        Request::MarketItem { app_id, name, language } => {
            let body = get(&format!("market/listings/{app_id}/{}", crate::market::encode(&name)), &[("l", &language)]).await?;
            market::read_item(&body, &answers(&body)?, app_id, &name).map(|i| Page::MarketItem(Box::new(i)))
        }
        Request::MarketOffers { of, start, language } => market::offers(web, &of, start, &language).await.map(Page::MarketOffers),
    }
}

/// Fill in the names of games and add-ons, and drop those that have none.
async fn name_apps(apps: &mut Vec<(AppId, String, u64)>, language: &str) {
    if apps.is_empty() {
        return;
    }
    let ids: Vec<Value> = apps.iter().map(|a| serde_json::json!({ "appid": a.0 })).collect();
    let input = serde_json::json!({ "ids": ids, "context": { "language": language, "country_code": "US" } }).to_string();
    // Signed out: the names are the same for everybody.
    let answer = match crate::http().get("https://api.steampowered.com/IStoreBrowseService/GetItems/v1").query(&[("input_json", input)]).send().await {
        Ok(r) => r.json::<Value>().await.unwrap_or(Value::Null),
        Err(_) => Value::Null,
    };
    for item in rows(&answer["response"]["store_items"]) {
        if let Some(app) = apps.iter_mut().find(|a| a.0 as u64 == number(item, "appid")) {
            app.1 = text(item, "name");
        }
    }
    apps.retain(|a| !a.1.is_empty());
    apps.sort_by_key(|a| a.1.to_lowercase());
}

// ---------- JSON of the newer pages ----------

/// The questions a page asked while Steam built it, and their answers. The
/// first word of a question says what it is ("workshop_query").
pub(crate) type Answers = Vec<(Value, Value)>;

fn answers(body: &str) -> Result<Answers, String> {
    const MARK: &str = "\"queryData\":";
    let missing = || "Steam didn't send this page".to_string();
    let at = body.find(MARK).ok_or_else(missing)? + MARK.len();
    let json = serde_json::Deserializer::from_str(&body[at..]).into_iter::<String>().next().ok_or_else(missing)?.map_err(|e| e.to_string())?;
    let v: Value = serde_json::from_str(&json).map_err(|e| e.to_string())?;
    Ok(rows(&v["queries"]).iter().map(|q| (q["queryKey"].clone(), q["state"]["data"].clone())).collect())
}

/// The first answer whose question starts with `name`, whatever its version
/// ("workshop_config_v8").
fn answer<'a>(all: &'a Answers, name: &str) -> &'a Value {
    all.iter().find(|(key, _)| key[0].as_str().is_some_and(|k| k.starts_with(name))).map_or(&Value::Null, |a| &a.1)
}

fn rows(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], |a| a)
}

fn text(v: &Value, key: &str) -> String {
    v[key].as_str().unwrap_or_default().trim().to_owned()
}

/// Steam writes large numbers as text.
fn number(v: &Value, key: &str) -> u64 {
    match &v[key] {
        Value::String(s) => s.parse().unwrap_or(0),
        n => n.as_u64().unwrap_or(0),
    }
}

/// An address of one of Steam's picture servers.
fn web_picture(url: &str) -> Option<String> {
    crate::hub::valid_http_url(url)
}

// ---------- hub ----------

fn parse_hub_head(html: &str) -> HubHead {
    let words = |open: &str| element(html, open).map(strip_tags).unwrap_or_default();
    // "7,666 in group chat": the first number of the line.
    let count = |s: String| s.split_whitespace().find(|w| w.chars().next().is_some_and(|c| c.is_ascii_digit())).unwrap_or_default().to_owned();
    HubHead {
        posts: crate::feed::parse_explore(html.split_once("id=\"apphub_InitialContent\"").map_or("", |h| h.1)),
        name: words("<div class=\"apphub_AppName"),
        playing: count(words("<span class=\"apphub_NumInApp\"")),
        chatting: count(words("<span class=\"apphub_Chat")),
        picture: html.find("class=\"apphub_StoreAppLogo\"").and_then(|at| between(&html[at..], "src=\"", "\"")).and_then(web_picture),
        text: words("<div class=\"apphub_StoreAppText\""),
        discount: words("<div class=\"discount_pct\""),
        before: words("<div class=\"discount_original_price\""),
        price: Some(words("<div class=\"discount_final_price\"")).filter(|p| !p.is_empty()).unwrap_or_else(|| words("<div class=\"price\"")),
    }
}

fn parse_guides(html: &str, app: AppId) -> Guides {
    let digits = |s: &str| s.chars().filter(char::is_ascii_digit).collect::<String>().parse::<u64>().unwrap_or(0);
    let categories = html
        .split("class=\"guide_home_category_selection\"")
        .skip(1)
        .filter_map(|block| {
            let tag = decode(between(block, "requiredtags[]=", "&").or_else(|| between(block, "requiredtags[]=", "\""))?);
            Some((tag, strip_tags(element(block, "<div class=\"guide_home_category_name\"")?), digits(element(block, "<div class=\"guide_home_category_count\"")?)))
        })
        .collect();
    let guides: Vec<Shared> = html
        .split("class=\"workshopItemCollection ")
        .skip(1)
        .filter_map(|block| {
            let words = |open: &str| element(block, open).map(strip_tags).unwrap_or_default();
            // The picture of the stars is named after their number: "4-star.png".
            let stars = between(block, "class=\"fileRating\" src=\"", "-star").and_then(|s| s.chars().last()?.to_digit(10)).map(|n| n as u8);
            Some(Shared {
                author: words("<span class=\"workshopItemAuthorName\""),
                stars: stars.filter(|n| (1..=5).contains(n)),
                votes: 0,
                entry: FileEntry {
                    id: between(block, "data-publishedfileid=\"", "\"")?.parse().ok()?,
                    app_id: app,
                    title: words("<div class=\"workshopItemTitle\""),
                    description: words("<div class=\"workshopItemShortDesc\""),
                    preview: block.find("class=\"workshopItemPreviewImage").and_then(|at| between(&block[at..], "src=\"", "\"")).map(decode).and_then(|u| web_picture(&u)),
                    ..Default::default()
                },
            })
        })
        .collect();
    // "Showing 1-30 of 748 entries": the last number. The front names it with its button.
    let paging = element(html, "<div class=\"workshopBrowsePagingInfo\"").map(strip_tags).unwrap_or_default();
    let numbers = |s: &str| s.split(|c: char| c.is_whitespace() || c == '-').map(digits).filter(|n| *n > 0).next_back();
    let front = html.rsplit_once("class=\"guides_home_view_all_link\"").and_then(|(_, rest)| between(rest, "(", ")")).map(digits);
    Guides { game: element(html, "<div class=\"apphub_AppName").map(strip_tags).unwrap_or_default(), categories, total: numbers(&paging).or(front).unwrap_or(guides.len() as u64), guides }
}

// ---------- Workshop ----------

/// The Workshops in a page of the list.
fn parse_shops(html: &str) -> Vec<Shop> {
    html.split("class=\"app\"")
        .skip(1)
        .filter_map(|block| {
            let logo = &block[block.find("class=\"appLogo\"")?..];
            let digits = |s: &str| s.chars().filter(char::is_ascii_digit).collect::<String>().parse().unwrap_or(0);
            Some(Shop {
                app_id: between(block, "/app/", "/")?.parse().ok()?,
                name: decode(between(logo, "alt=\"", "\"").unwrap_or_default()),
                logo: between(logo, "src=\"", "\"").map(decode).and_then(|u| web_picture(&u)),
                item: between(block, "url('", "'").map(decode).and_then(|u| web_picture(&u)),
                items: element(block, "<div class=\"appNumItems\"").map_or(0, digits),
                new: block.contains("class=\"appNew\""),
            })
        })
        .collect()
}

fn parse_announcements(html: &str) -> Vec<Announcement> {
    html.split("<div class=\"announcement detailBox\">")
        .skip(1)
        .filter_map(|block| {
            let head = element(block, "<div class=\"headline\"")?;
            let byline = strip_tags(element(block, "<div class=\"byline\"").unwrap_or_default());
            let (when, author) = byline.rsplit_once(" - ").unwrap_or((&byline, ""));
            let after = &block[block.find("commentthread").or_else(|| block.find("comment")).unwrap_or(block.len())..];
            Some(Announcement {
                title: strip_tags(head),
                url: between(head, "href=\"", "\"").and_then(web_picture)?,
                when: when.trim().to_owned(),
                author: author.trim().to_owned(),
                html: element(block, "<div class=\"bodytext\"").unwrap_or_default().trim().to_owned(),
                comments: strip_tags(after).split_whitespace().find_map(|w| w.replace([',', '.', '\u{a0}'], "").parse().ok()).unwrap_or(0),
            })
        })
        .collect()
}

/// What a page says about the Workshop itself.
fn read_about(all: &Answers, app: AppId) -> About {
    let config = answer(all, "workshop_config");
    let counts = answer(all, "workshop_tag_facets");
    let count = |tag: &str| rows(counts).iter().find(|c| c["value"].as_str().is_some_and(|v| v.eq_ignore_ascii_case(tag))).map_or(0, |c| number(c, "count"));
    let declared = all.iter().find(|(key, _)| key[0].as_str().is_some_and(|k| k.starts_with("declared_tags")) && key[1] == app).map_or(&Value::Null, |a| &a.1);
    let groups = ["readytouse_tags", "mtx_tags"].map(|k| rows(&declared[k])).into_iter().find(|g| !g.is_empty()).unwrap_or_default();
    About {
        name: text(answer(all, "apphub"), "name"),
        title: text(config, "workshop_title"),
        text: text(config, "workshop_desc"),
        picture: Some(text(config, "workshop_header")).filter(|h| h.chars().all(|c| c.is_ascii_hexdigit()) && !h.is_empty()).map(|h| format!("https://shared.fastly.steamstatic.com/community_assets/images/apps/{app}/{h}.jpg")),
        more: crate::hub::valid_http_url(&text(config, "instructionsURL")).unwrap_or_default(),
        from_lists: config["cansubscribefrombrowseview"] == true,
        played: config["showplayeditemsfilter"] == true,
        tags: groups
            .iter()
            .map(|g| Tags {
                name: text(g, "name"),
                single: g["htmlelement"] == "dropdown",
                tags: rows(&g["tags"]).iter().filter(|t| t["admin_only"] != true).map(|t| (text(t, "name"), text(t, "display_name"), count(&text(t, "name")))).filter(|t| !t.0.is_empty()).collect(),
            })
            .filter(|g| !g.tags.is_empty())
            .collect(),
        needs: rows(answer(all, "workshop_required_dlc")).iter().map(|d| (number(d, "appid"), number(d, "count"))).map(|(id, n)| (id as AppId, String::new(), n)).collect(),
    }
}

fn read_shared(all: &Answers, v: &Value) -> Shared {
    let creator = text(v, "creator");
    let person = all.iter().find(|(key, _)| key[0] == "PlayerLinkDetails" && key[1] == creator.as_str()).map_or(&Value::Null, |a| &a.1);
    let kinds: Vec<u32> = rows(&v["content_descriptorids"]).iter().filter_map(Value::as_u64).map(|c| c as u32).collect();
    Shared {
        author: text(&person["public_data"], "persona_name"),
        stars: v["star_rating"].as_i64().filter(|n| (1..=5).contains(n)).map(|n| n as u8),
        votes: number(v, "total_votes") as u32,
        entry: FileEntry {
            id: number(v, "publishedfileid"),
            app_id: number(v, "consumer_appid") as AppId,
            title: text(v, "title"),
            preview: web_picture(&text(v, "preview_url")),
            description: text(v, "short_description"),
            creator: creator.parse().unwrap_or(0),
            size: number(v, "file_size"),
            subscriptions: number(v, "subscriptions"),
            favorited: number(v, "favorited"),
            views: number(v, "views"),
            created: number(v, "time_created"),
            updated: number(v, "time_updated"),
            comments: number(v, "num_comments_public") as u32,
            tags: rows(&v["tags"]).iter().map(|t| text(t, "display_name")).filter(|t| !t.is_empty()).collect(),
            mature: kinds.iter().any(|c| crate::hub::MATURE.contains(&(*c as i32))),
            kinds,
            ..Default::default()
        },
    }
}

/// Entries of a list that can be shown: what is gone has no number.
fn read_list(all: &Answers, v: &Value) -> Vec<Shared> {
    rows(v).iter().map(|i| read_shared(all, i)).filter(|s| s.entry.id != 0).collect()
}

fn read_home(all: &Answers, app: AppId) -> Result<Home, String> {
    // Steam's EPublishedFileQueryType, and the days for the popular ones.
    let list = |kind: u64, days: Option<u64>| {
        let found = all.iter().find(|(key, _)| key[0] == "workshop_query" && key[1]["query_type"] == kind && days.is_none_or(|d| key[1]["days"] == d));
        found.map(|a| read_list(all, &a.1)).unwrap_or_default()
    };
    let home = Home { about: read_about(all, app), week: list(3, Some(7)), popular: list(3, Some(90)), subscribed: list(9, None), updated: list(21, None), newest: list(1, None), required: list(22, None) };
    if home.about.name.is_empty() && home.popular.is_empty() { Err("Steam didn't send this page".into()) } else { Ok(home) }
}

fn read_items(all: &Answers, app: AppId) -> Result<Items, String> {
    let list = answer(all, "workshop_browse");
    if list.is_null() {
        return Err("Steam didn't send this page".into());
    }
    Ok(Items { about: read_about(all, app), items: read_list(all, &list["results"]), total: number(list, "total_count"), pages: number(list, "total_pages") as u32 })
}

// ---------- discussions ----------

fn parse_forums(html: &str) -> Result<ForumIndex, String> {
    let count = |s: Option<&str>| s.map(strip_tags).unwrap_or_default().chars().filter(char::is_ascii_digit).collect::<String>().parse().unwrap_or(0);
    // The tab with the forums of Steam comes first, the tools after it.
    let mut tabs = html.split("class=\"forum_list_ctn\"").skip(1);
    let lines = |tab: &str| -> Vec<ForumLine> {
        tab.split("class=\"discussions_forum_row ")
            .skip(1)
            .filter_map(|row| {
                Some(ForumLine {
                    name: strip_tags(element(row, "<div class=\"discussions_forumlist_forumname")?),
                    url: between(row, "href=\"", "\"").and_then(web_picture)?,
                    picture: None,
                    last_post: between(row, "data-timestamp=\"", "\"").and_then(|t| t.parse().ok()).unwrap_or(0),
                    topics: count(element(row, "<div class=\"discussions_forumlist_topiccount\"")),
                })
            })
            .collect()
    };
    let features = html
        .split("class=\"recent_game_discussion quasi_official_group\"")
        .skip(1)
        .filter_map(|block| {
            Some(ForumLine {
                name: strip_tags(element(block, "<div class=\"recent_game_discussion_name")?),
                url: between(block, "href=\"", "\"").and_then(web_picture)?,
                picture: between(block, "<img src=\"", "\"").and_then(web_picture),
                last_post: 0,
                topics: count(element(block, "<div class=\"recent_game_discussion_count")),
            })
        })
        .collect();
    let index = ForumIndex { steam: tabs.next().map(lines).unwrap_or_default(), tools: tabs.next().map(lines).unwrap_or_default(), features };
    if index.steam.is_empty() { Err("Steam didn't send this page".into()) } else { Ok(index) }
}

fn parse_game_forums(html: &str) -> Vec<GameForum> {
    html.split("class=\"discussions_game_header")
        .skip(1)
        .filter_map(|block| {
            let link = &block[block.find("class=\"whiteLink\"")?..];
            let app_id = between(link, "/app/", "/")?.parse().ok()?;
            let count = element(block, "<span class=\"discussions_total_count\"")?;
            Some(GameForum {
                app_id,
                name: strip_tags(between(link, ">", "</a>")?),
                picture: between(block, "<img src=\"", "\"").and_then(|u| web_picture(&u.replace("&amp;", "&"))),
                topics: count.chars().filter(char::is_ascii_digit).collect::<String>().parse().unwrap_or(0),
                newest: crate::hub::topics_in(block),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests;
