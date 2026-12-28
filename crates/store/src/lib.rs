//! The Steam store, natively: JSON endpoints in, Rust structs out. The UI
//! renders everything itself; no embedded browser.
//!
//! Checkout is the one exception: Steam only takes payments on its website,
//! so "Purchase" opens the store page in the system browser.

pub mod browse;
pub mod charts;
pub mod disk;
pub mod gift;
pub mod events;
pub mod itad;
pub mod offers;
pub mod page;
pub mod points;
pub mod query;
pub mod sale;
pub mod search;
pub mod html;

use model::AppId;
use serde::Deserialize;
use std::collections::HashMap;

const BASE: &str = "https://store.steampowered.com/api";

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("network error: {0}")]
    Http(#[from] reqwest::Error),
    #[error("It isn't in the store, or not in the store of your country.")]
    NotFound(AppId),
    #[error("unexpected answer from Steam: {0}")]
    Json(#[from] serde_json::Error),
    #[error("unexpected answer from Steam: {0}")]
    Unexpected(String),
}

pub type Result<T> = std::result::Result<T, Error>;

/// How long saved store pages are used before asking Steam again.
const DETAILS_FOR: std::time::Duration = std::time::Duration::from_secs(6 * 60 * 60);

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Price {
    /// Minor units (cents). `Some(0)` = free, `None` = unknown or not for sale.
    pub initial: Option<u64>,
    pub final_: Option<u64>,
    pub discount: u8,
    /// Empty when Steam only sends ready-made text (store queries).
    pub currency: String,
    /// The prices as Steam wrote them, when it did. Preferred over formatting
    /// the amounts, which needs `currency`.
    pub formatted: Option<String>,
    pub formatted_initial: Option<String>,
    /// The lowest price of the last 30 days, for a price that Steam shows
    /// without a percentage, as the law of some countries (France) wants it.
    pub lowest: Option<String>,
}

impl Price {
    /// Like Steam writes it: "$19.99", "4 480₸", "1 999 ₽"…
    pub fn format(cents: u64, currency: &str) -> String {
        model::format_price(cents as i64, currency)
    }
    /// Empty when there is no price to show.
    pub fn label(&self) -> String {
        match self.final_ {
            None => String::new(),
            Some(0) => "Free".into(),
            Some(c) => self.formatted.clone().unwrap_or_else(|| Self::format(c, &self.currency)),
        }
    }
    pub fn original_label(&self) -> Option<String> {
        if self.discount == 0 {
            return None;
        }
        self.formatted_initial.clone().or_else(|| self.initial.map(|c| Self::format(c, &self.currency)))
    }
}

/// A store listing card.
#[derive(Debug, Clone)]
pub struct Item {
    pub app_id: AppId,
    pub name: String,
    /// 460x215 header.
    pub header: String,
    /// 616x353 capsule, when the endpoint provides one.
    pub large: Option<String>,
    /// 231x87 capsule for rows and the tall picture of the front page, 374x448.
    /// Steam's own answers for lists leave them out; [`StoreClient::complete`] adds them.
    pub small: Option<String>,
    pub tall: Option<String>,
    pub price: Price,
    pub windows: bool,
}

#[derive(Debug, Clone)]
pub struct Section {
    pub id: String,
    pub title: String,
    pub items: Vec<Item>,
}

#[derive(Debug, Clone, Default)]
pub struct Details {
    pub app_id: AppId,
    pub name: String,
    pub kind: String,
    pub short_description: String,
    pub about: Vec<html::Block>,
    /// The same as Steam sent it, with the films that `about` leaves out.
    pub about_html: String,
    pub header: String,
    pub background: String,
    pub developers: Vec<String>,
    pub publishers: Vec<String>,
    pub genres: Vec<String>,
    /// Features with Steam's number for each: 2 is single-player, 22 achievements.
    pub categories: Vec<(u32, String)>,
    pub release_date: String,
    pub coming_soon: bool,
    pub is_free: bool,
    pub price: Option<Price>,
    pub price_text: Option<String>,
    pub screenshots: Vec<Screenshot>,
    /// One for each system the game runs on, when its makers wrote something there.
    pub requirements: Vec<Requirements>,
    pub metacritic: Option<u32>,
    pub recommendations: Option<u64>,
    /// How many achievements the game has, and the name and picture of the first ones.
    pub achievements: (u64, Vec<(String, String)>),
    pub platforms: (bool, bool, bool),
    pub languages: String,
    pub website: Option<String>,
    /// Steam content descriptor ids (1 = some nudity, 2 = violence/gore,
    /// 3 = adult-only sexual content, 4 = frequent nudity, 5 = mature).
    pub content_descriptors: Vec<u32>,
    pub content_notes: Option<String>,
    /// Package to add to the cart: the one that `price` is for.
    pub package_id: Option<u32>,
    /// The other packages for sale that Steam lists. Some have no price: they
    /// are not for players.
    pub editions: Vec<u32>,
    /// DLC app ids.
    pub dlc: Vec<AppId>,
    /// The game that an add-on, a soundtrack or a demo belongs to.
    pub base_game: Option<(AppId, String)>,
    /// Its demo, the first one if it has several.
    pub demo: Option<AppId>,
}

/// A system with builds of its own, in the order of Steam's tabs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum System {
    Windows,
    Mac,
    Linux,
}

impl System {
    /// The one Aurora runs on.
    pub const HERE: System = if cfg!(windows) {
        System::Windows
    } else if cfg!(target_os = "macos") {
        System::Mac
    } else {
        System::Linux
    };
}

/// What a game needs on one system. One of the two lists can be empty.
#[derive(Debug, Clone, PartialEq)]
pub struct Requirements {
    pub system: System,
    pub minimum: Vec<html::Block>,
    pub recommended: Vec<html::Block>,
}

#[derive(Debug, Clone)]
pub struct Screenshot {
    pub thumb: String,
    pub full: String,
}

#[derive(Clone)]
pub struct StoreClient {
    pub(crate) http: reqwest::Client,
    pub country: String,
    pub language: String,
    /// What was saved on disk before this is not wanted any more.
    since: Option<std::time::Instant>,
}

impl Default for StoreClient {
    fn default() -> Self {
        Self::new("us", "english")
    }
}

impl StoreClient {
    pub fn new(country: &str, language: &str) -> Self {
        static HTTP: std::sync::LazyLock<reqwest::Client> = std::sync::LazyLock::new(|| {
            reqwest::Client::builder()
                .user_agent(concat!("Aurora/", env!("CARGO_PKG_VERSION")))
                .build()
                .expect("http client")
        });
        Self { http: HTTP.clone(), country: country.into(), language: language.into(), since: None }
    }

    /// Price history from IsThereAnyDeal (needs the user's API key).
    pub async fn price_history(&self, key: &str, app: AppId) -> Result<itad::PriceHistory> {
        itad::history(&self.http, key, app, &self.country).await
    }

    /// Same client with a different region/language (prices and text follow them).
    pub fn with_locale(&self, country: &str, language: &str) -> Self {
        Self { http: self.http.clone(), country: country.to_lowercase(), language: language.into(), since: self.since }
    }

    /// From now on ask Steam, and not the disk, for what was saved so far.
    pub fn reload(&mut self) {
        self.since = Some(std::time::Instant::now());
    }

    async fn get<T: for<'de> Deserialize<'de>>(&self, url: &str) -> Result<T> {
        Ok(self.http.get(url).send().await?.error_for_status()?.json().await?)
    }

    /// JSON through the disk cache ([`disk`]): an answer saved less than
    /// `max_age` ago is used without asking Steam, and when Steam can't be
    /// reached an older one is used.
    pub(crate) async fn cached_json<T: for<'de> Deserialize<'de>>(&self, req: reqwest::RequestBuilder, max_age: std::time::Duration) -> Result<T> {
        let req = req.build()?;
        let key = req.url().to_string();
        let max_age = self.since.map_or(max_age, |since| max_age.min(since.elapsed()));
        if let Some(v) = disk::read(&key, max_age).and_then(|b| serde_json::from_slice(&b).ok()) {
            return Ok(v);
        }
        let fetched: Result<Vec<u8>> = async { Ok(self.http.execute(req).await?.error_for_status()?.bytes().await?.to_vec()) }.await;
        match fetched {
            Ok(bytes) => {
                let v = serde_json::from_slice(&bytes)?;
                disk::write(&key, &bytes);
                Ok(v)
            }
            Err(e) => disk::read_any(&key).and_then(|b| serde_json::from_slice(&b).ok()).ok_or(e),
        }
    }

    /// Store front page: spotlight items plus the standard rows.
    pub async fn front(&self) -> Result<(Vec<Item>, Vec<Section>)> {
        let q = format!("cc={}&l={}", self.country, self.language);
        let featured: RawFeatured = self.get(&format!("{BASE}/featured?{q}")).await?;
        let mut spotlight: Vec<Item> = featured
            .large_capsules
            .into_iter()
            .chain(featured.featured_win)
            .filter(|i| i.kind == 0)
            .map(Item::from)
            .collect();
        dedup(&mut spotlight);

        let cats: HashMap<String, serde_json::Value> = self.get(&format!("{BASE}/featuredcategories?{q}")).await?;
        let mut sections = Vec::new();
        for key in ["specials", "top_sellers", "new_releases", "coming_soon"] {
            let Some(v) = cats.get(key) else { continue };
            let Ok(cat) = serde_json::from_value::<RawCategory>(v.clone()) else { continue };
            let mut items: Vec<Item> = cat.items.into_iter().filter(|i| i.kind == 0).map(Item::from).collect();
            dedup(&mut items);
            if !items.is_empty() {
                sections.push(Section { id: key.into(), title: cat.name, items });
            }
        }
        self.complete(spotlight.iter_mut().chain(sections.iter_mut().flat_map(|s| s.items.iter_mut())).collect()).await;
        Ok((spotlight, sections))
    }

    /// Fill in what the front page and search answers leave out: the small and
    /// the tall picture, and prices. They give no price both for free games and
    /// for things that aren't sold here (hardware in some countries, games not
    /// out yet). Ask Steam which is which, so only free ones say "Free".
    async fn complete(&self, mut items: Vec<&mut Item>) {
        let mut ids: Vec<AppId> = items.iter().map(|i| i.app_id).collect();
        ids.sort_unstable();
        ids.dedup();
        // Unknown: show no price rather than a wrong "Free".
        let known: HashMap<AppId, query::QueryItem> = self.items(&ids).await.unwrap_or_default().into_iter().map(|q| (q.app_id, q)).collect();
        for i in &mut items {
            i.fill_in(known.get(&i.app_id));
        }
    }

    /// Everything by one developer or publisher (`kind` is "developer" or
    /// "publisher"), like the store's developer and publisher pages.
    pub async fn creator(&self, kind: &str, name: &str) -> Result<Vec<Item>> {
        let mut ids: Vec<AppId> = Vec::new();
        // Steam's search pages give 50 at a time; a few pages covers almost anyone.
        for page in 0..4 {
            let (found, total) = self.results_page(&[(kind, name.to_owned())], page * search::PAGE).await?;
            let before = ids.len();
            for id in found {
                if !ids.contains(&id) {
                    ids.push(id);
                }
            }
            if ids.len() == before || ids.len() as u64 >= total {
                break;
            }
        }
        let cards = self.items(&ids).await?;
        // Keep Steam's order (by relevance / release).
        Ok(ids
            .iter()
            .filter_map(|id| cards.iter().find(|c| c.app_id == *id))
            .map(|c| Item { app_id: c.app_id, name: c.name.clone(), header: c.header.clone(), large: None, small: c.small.clone(), tall: c.tall.clone(), price: c.price.clone(), windows: c.platforms.0 })
            .collect())
    }

    pub async fn search(&self, term: &str) -> Result<Vec<Item>> {
        let resp: RawSearch = self
            .http
            .get(format!("{BASE}/storesearch/"))
            .query(&[("term", term), ("cc", &self.country), ("l", &self.language)])
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        let mut items: Vec<Item> = resp
            .items
            .into_iter()
            .filter(|i| i.kind == "app")
            .map(|i| Item {
                app_id: i.id,
                header: model::art::header(i.id),
                large: None,
                small: None,
                tall: None,
                name: i.name,
                windows: i.platforms.windows,
                price: i
                    .price
                    .map(|p| Price {
                        discount: discount(p.initial, p.final_),
                        initial: Some(p.initial),
                        final_: Some(p.final_),
                        currency: p.currency,
                        ..Default::default()
                    })
                    .unwrap_or_default(),
            })
            .collect();
        self.complete(items.iter_mut().collect()).await;
        Ok(items)
    }

    /// The games and programs that the store suggests for the start of a name. It
    /// also has soundtracks, add-ons and mods, which Steam's chat leaves out.
    pub async fn suggest(&self, term: &str) -> Result<Vec<(AppId, String)>> {
        let url = "https://store.steampowered.com/search/suggest";
        let query = [("term", term), ("f", "json"), ("cc", &self.country), ("l", &self.language)];
        let all: Vec<Suggestion> = self.http.get(url).query(&query).timeout(std::time::Duration::from_secs(8)).send().await?.error_for_status()?.json().await?;
        Ok(all.into_iter().filter_map(Suggestion::game).collect())
    }

    pub async fn details(&self, id: AppId) -> Result<Details> {
        self.details_with_cache(id, DETAILS_FOR).await
    }

    /// Reload a page on explicit retry, even if its previous response was cached.
    pub async fn refresh_details(&self, id: AppId) -> Result<Details> {
        self.details_with_cache(id, std::time::Duration::ZERO).await
    }

    async fn details_with_cache(&self, id: AppId, max_age: std::time::Duration) -> Result<Details> {
        let url = format!("{BASE}/appdetails?appids={id}&cc={}&l={}", self.country, self.language);
        let mut raw: HashMap<String, RawEnvelope> = self.cached_json(self.http.get(&url), max_age).await?;
        let d = raw.remove(&id.to_string()).filter(|e| e.success).and_then(|e| e.data).ok_or(Error::NotFound(id))?;
        Ok(d.read(id))
    }
}

impl RawDetails {
    fn read(self, id: AppId) -> Details {
        let d = self;
        let platforms = d.platforms.map(|p| (p.windows, p.mac, p.linux)).unwrap_or((true, false, false));
        // Steam also sends lists without a line, for systems the game does not run on.
        let needs = [(System::Windows, platforms.0, &d.pc_requirements), (System::Mac, platforms.1, &d.mac_requirements), (System::Linux, platforms.2, &d.linux_requirements)]
            .into_iter()
            .filter(|(_, runs, _)| *runs)
            .map(|(system, _, raw)| {
                let list = |key: &str| raw[key].as_str().map(requirements).unwrap_or_default();
                Requirements { system, minimum: list("minimum"), recommended: list("recommended") }
            })
            .filter(|r| !(r.minimum.is_empty() && r.recommended.is_empty()))
            .collect();
        let group = d.package_groups.iter().find(|g| g.name == "default").or(d.package_groups.first());
        // A free pass can stand before the game itself, whose price is the one above the list.
        let price = d.price_overview.as_ref().map(|p| p.final_);
        let sold = || group.into_iter().flat_map(|g| &g.subs).filter(|s| d.is_free || !s.is_free_license);
        let main = sold().find(|s| Some(s.price_in_cents_with_discount) == price).or(sold().next()).or(group.and_then(|g| g.subs.first()));
        let package_id = main.map(|s| s.packageid).or(d.packages.first().copied());
        Details {
            app_id: id,
            name: d.name,
            kind: d.kind,
            short_description: html::text(&d.short_description),
            about: html::parse(&d.about_the_game),
            about_html: d.about_the_game,
            achievements: d.achievements.map(|a| (a.total, a.highlighted.into_iter().filter_map(|a| Some((a.name, html::valid_http_url(&a.path)?))).collect())).unwrap_or_default(),
            header: html::valid_http_url(&d.header_image).unwrap_or_else(|| model::art::header(id)),
            background: d.background_raw.or(d.background).and_then(|s| html::valid_http_url(&s)).unwrap_or_default(),
            developers: d.developers,
            publishers: d.publishers,
            genres: d.genres.into_iter().map(|g| g.description).collect(),
            categories: d.categories.into_iter().map(|g| (whole(&g.id).unwrap_or(0), g.description)).collect(),
            release_date: d.release_date.as_ref().map(|r| r.date.clone()).unwrap_or_default(),
            coming_soon: d.release_date.map(|r| r.coming_soon).unwrap_or(false),
            is_free: d.is_free,
            price_text: d.price_overview.as_ref().map(|p| p.final_formatted.clone()),
            price: d.price_overview.map(|p| Price {
                initial: Some(p.initial),
                final_: Some(p.final_),
                discount: p.discount_percent,
                currency: p.currency,
                ..Default::default()
            }),
            screenshots: d
                .screenshots
                .into_iter()
                .filter_map(|s| Some(Screenshot { thumb: html::valid_http_url(&s.path_thumbnail)?, full: html::valid_http_url(&s.path_full)? }))
                .collect(),
            requirements: needs,
            metacritic: d.metacritic.map(|m| m.score),
            recommendations: d.recommendations.map(|r| r.total),
            platforms,
            languages: html::text(&d.supported_languages),
            website: d.website.and_then(|w| html::valid_http_url(&w)),
            content_descriptors: d.content_descriptors.as_ref().map(|c| c.ids.clone()).unwrap_or_default(),
            content_notes: d.content_descriptors.and_then(|c| c.notes).filter(|n| !n.is_empty()),
            package_id,
            // Groups of another form are lists to choose from: a subscription, coins of a game.
            editions: d.package_groups.iter().filter(|g| whole(&g.display_type) == Some(0)).flat_map(|g| &g.subs).filter(|s| !s.is_free_license).map(|s| s.packageid).filter(|p| Some(*p) != package_id).collect(),
            dlc: d.dlc,
            base_game: whole(&d.fullgame["appid"]).map(|id| (id, d.fullgame["name"].as_str().unwrap_or_default().to_owned())),
            demo: whole(&d.demos[0]["appid"]),
        }
    }
}

/// System requirements without the leading "Minimum:" / "Recommended:" label
/// (the UI shows its own heading).
fn requirements(src: &str) -> Vec<html::Block> {
    let mut blocks = html::parse(src);
    if let Some(html::Block::Paragraph(runs)) = blocks.first() {
        if runs.len() == 1 && runs[0].0.trim_end().ends_with(':') && runs[0].0.len() < 40 {
            blocks.remove(0);
        }
    }
    blocks
}

fn dedup(items: &mut Vec<Item>) {
    let mut seen = std::collections::HashSet::new();
    items.retain(|i| seen.insert(i.app_id));
}

fn discount(initial: u64, final_: u64) -> u8 {
    if initial == 0 || final_ >= initial { 0 } else { (100 - (final_ * 100 + initial / 2) / initial) as u8 }
}

/// Store page URL, used for checkout in the browser.
pub fn store_url(id: AppId) -> String {
    format!("https://store.steampowered.com/app/{id}")
}

// ---- raw JSON ----

#[derive(Deserialize)]
struct RawFeatured {
    #[serde(default)]
    large_capsules: Vec<RawItem>,
    #[serde(default)]
    featured_win: Vec<RawItem>,
}

#[derive(Deserialize)]
struct RawCategory {
    #[serde(default)]
    name: String,
    #[serde(default)]
    items: Vec<RawItem>,
}

#[derive(Deserialize)]
struct RawItem {
    id: AppId,
    #[serde(rename = "type", default)]
    kind: u8,
    name: String,
    #[serde(default)]
    discount_percent: u8,
    original_price: Option<u64>,
    final_price: Option<u64>,
    #[serde(default)]
    currency: String,
    #[serde(default)]
    header_image: String,
    large_capsule_image: Option<String>,
    #[serde(default)]
    windows_available: bool,
}

impl Item {
    /// Take from `known`, what Steam says about the game itself, what a list left out.
    fn fill_in(&mut self, known: Option<&query::QueryItem>) {
        if self.price.final_.unwrap_or(0) == 0 {
            self.price = known.map(|q| q.price.clone()).unwrap_or_default();
        }
        let Some(q) = known else { return };
        (self.small, self.tall) = (q.small.clone(), q.tall.clone());
        // A search tells two prices only. Steam's own percentage goes before the
        // one worked out from them.
        if q.price.final_ == self.price.final_ {
            self.price.discount = q.price.discount;
            self.price.lowest = q.price.lowest.clone();
        }
    }
}

impl From<RawItem> for Item {
    fn from(i: RawItem) -> Self {
        Item {
            app_id: i.id,
            header: html::valid_http_url(&i.header_image).unwrap_or_else(|| model::art::header(i.id)),
            large: i.large_capsule_image.and_then(|s| html::valid_http_url(&s)),
            small: None,
            tall: None,
            name: i.name,
            windows: i.windows_available,
            price: Price {
                initial: i.original_price,
                final_: i.final_price,
                discount: i.discount_percent,
                currency: i.currency,
                ..Default::default()
            },
        }
    }
}

#[derive(Deserialize)]
struct Suggestion {
    #[serde(rename = "type")]
    kind: String,
    id: String,
    name: String,
}

impl Suggestion {
    fn game(self) -> Option<(AppId, String)> {
        matches!(&self.kind[..], "game" | "software").then_some(())?;
        Some((self.id.parse().ok()?, self.name))
    }
}

#[derive(Deserialize)]
struct RawSearch {
    #[serde(default)]
    items: Vec<RawSearchItem>,
}

#[derive(Deserialize)]
struct RawSearchItem {
    #[serde(rename = "type")]
    kind: String,
    id: AppId,
    name: String,
    price: Option<RawSearchPrice>,
    #[serde(default)]
    platforms: RawPlatforms,
}

#[derive(Deserialize)]
struct RawSearchPrice {
    currency: String,
    initial: u64,
    #[serde(rename = "final")]
    final_: u64,
}

#[derive(Deserialize, Default)]
struct RawPlatforms {
    #[serde(default)]
    windows: bool,
    #[serde(default)]
    mac: bool,
    #[serde(default)]
    linux: bool,
}

#[derive(Deserialize)]
struct RawEnvelope {
    success: bool,
    data: Option<RawDetails>,
}

#[derive(Deserialize)]
struct RawDetails {
    name: String,
    #[serde(rename = "type", default)]
    kind: String,
    #[serde(default)]
    short_description: String,
    #[serde(default)]
    about_the_game: String,
    #[serde(default)]
    header_image: String,
    background: Option<String>,
    background_raw: Option<String>,
    #[serde(default)]
    is_free: bool,
    #[serde(default)]
    developers: Vec<String>,
    #[serde(default)]
    publishers: Vec<String>,
    #[serde(default)]
    genres: Vec<RawDesc>,
    #[serde(default)]
    categories: Vec<RawDesc>,
    release_date: Option<RawRelease>,
    price_overview: Option<RawPrice>,
    #[serde(default)]
    screenshots: Vec<RawShot>,
    #[serde(default)]
    pc_requirements: serde_json::Value,
    #[serde(default)]
    mac_requirements: serde_json::Value,
    #[serde(default)]
    linux_requirements: serde_json::Value,
    metacritic: Option<RawMeta>,
    recommendations: Option<RawRecs>,
    achievements: Option<RawAchievements>,
    platforms: Option<RawPlatforms>,
    #[serde(default)]
    supported_languages: String,
    website: Option<String>,
    content_descriptors: Option<RawDescriptors>,
    #[serde(default)]
    packages: Vec<u32>,
    #[serde(default)]
    package_groups: Vec<RawPackageGroup>,
    #[serde(default)]
    dlc: Vec<AppId>,
    #[serde(default)]
    fullgame: serde_json::Value,
    #[serde(default)]
    demos: serde_json::Value,
}

#[derive(Deserialize)]
struct RawPackageGroup {
    #[serde(default)]
    name: String,
    /// 0, or "1" as text.
    #[serde(default)]
    display_type: serde_json::Value,
    #[serde(default)]
    subs: Vec<RawSub>,
}

#[derive(Deserialize)]
struct RawSub {
    packageid: u32,
    #[serde(default)]
    is_free_license: bool,
    #[serde(default)]
    price_in_cents_with_discount: u64,
}

#[derive(Deserialize)]
struct RawDescriptors {
    #[serde(default)]
    ids: Vec<u32>,
    notes: Option<String>,
}

#[derive(Deserialize)]
struct RawDesc {
    #[serde(default)]
    id: serde_json::Value,
    description: String,
}

/// Steam writes the same kind of id as a number in one place and as text in another.
fn whole(v: &serde_json::Value) -> Option<u32> {
    v.as_u64().and_then(|n| n.try_into().ok()).or_else(|| v.as_str()?.parse().ok())
}

#[derive(Deserialize)]
struct RawRelease {
    #[serde(default)]
    coming_soon: bool,
    #[serde(default)]
    date: String,
}
#[derive(Deserialize)]
struct RawPrice {
    #[serde(default)]
    currency: String,
    initial: u64,
    #[serde(rename = "final")]
    final_: u64,
    #[serde(default)]
    discount_percent: u8,
    #[serde(default)]
    final_formatted: String,
}
#[derive(Deserialize)]
struct RawShot {
    path_thumbnail: String,
    path_full: String,
}
#[derive(Deserialize)]
struct RawMeta {
    score: u32,
}
#[derive(Deserialize)]
struct RawAchievements {
    #[serde(default)]
    total: u64,
    #[serde(default)]
    highlighted: Vec<RawAchievement>,
}
#[derive(Deserialize)]
struct RawAchievement {
    #[serde(default)]
    name: String,
    #[serde(default)]
    path: String,
}
#[derive(Deserialize)]
struct RawRecs {
    total: u64,
}

#[cfg(test)]
mod tests {
    #[test]
    fn discount_math() {
        assert_eq!(super::discount(2000, 1000), 50);
        assert_eq!(super::discount(0, 0), 0);
        // $17.99 instead of $29.99 is 40.01 % less: Steam writes -40%.
        assert_eq!(super::discount(2999, 1799), 40);
    }

    #[test]
    fn only_games_and_programs_are_suggested() {
        let answer = r#"[{"id":"620","type":"game","name":"Portal 2"},{"id":"1113550","type":"dlc","name":"A pack"},{"id":"601360","type":"mod","name":"A mod"},{"id":"598190","type":"music","name":"A soundtrack"},{"id":"1178460","type":"software","name":"Desktop Portal"},{"id":"x","type":"game","name":"?"}]"#;
        let all: Vec<super::Suggestion> = serde_json::from_str(answer).unwrap();
        assert_eq!(all.into_iter().filter_map(super::Suggestion::game).collect::<Vec<_>>(), [(620, "Portal 2".to_owned()), (1178460, "Desktop Portal".to_owned())]);
    }

    #[test]
    fn a_list_takes_pictures_prices_and_discounts_from_the_games_themselves() {
        use super::{Item, Price, query::QueryItem};
        let price = |cents, discount| Price { final_: Some(cents), discount, ..Default::default() };
        let item = |price| Item { app_id: 1, name: String::new(), header: String::new(), large: None, small: None, tall: None, price, windows: true };
        let known = QueryItem { small: Some("small".into()), tall: Some("tall".into()), price: price(49, 50), ..Default::default() };
        let mut sale = item(price(49, 51));
        sale.fill_in(Some(&known));
        assert_eq!((sale.price.discount, sale.small.as_deref(), sale.tall.as_deref()), (50, Some("small"), Some("tall")));
        // With what stands in the place of a percentage that is hidden.
        let told = QueryItem { price: Price { lowest: Some("0,49€".into()), ..price(49, 50) }, ..known.clone() };
        sale.fill_in(Some(&told));
        assert_eq!(sale.price.lowest.as_deref(), Some("0,49€"));
        // Another price than the one of the list: the list keeps its own.
        let mut other = item(price(300, 40));
        other.fill_in(Some(&known));
        assert_eq!(other.price, price(300, 40));
        // No price: the one of the game, or none at all.
        let mut unpriced = item(price(0, 0));
        unpriced.fill_in(Some(&known));
        assert_eq!(unpriced.price, price(49, 50));
        let mut unknown = item(price(0, 0));
        unknown.fill_in(None);
        assert_eq!(unknown.price, Price::default());
    }

    #[test]
    fn details_name_the_base_game_and_number_the_features() {
        let read = |json: &str| serde_json::from_str::<super::RawDetails>(json).unwrap().read(1);
        // Cut down from a real appdetails answer.
        let dlc = read(r#"{"name":"Shadow","type":"dlc","fullgame":{"appid":"1245620","name":"ELDEN RING"},"categories":[{"id":2,"description":"Solo"},{"id":62,"description":"Partage familial"}]}"#);
        assert_eq!(dlc.base_game, Some((1245620, "ELDEN RING".to_owned())));
        assert_eq!(dlc.categories, [(2, "Solo".to_owned()), (62, "Partage familial".to_owned())]);
        assert_eq!(read(r#"{"name":"Game","fullgame":[]}"#).base_game, None);
        // The demo of a game, cut down from the answer for Factorio.
        assert_eq!(read(r#"{"name":"Factorio","demos":[{"appid":452280,"description":"Factorio Demo"}]}"#).demo, Some(452280));
        assert_eq!((dlc.demo, read(r#"{"name":"Game","demos":[]}"#).demo), (None, None));
    }

    #[test]
    fn editions_are_the_packages_with_a_box_of_their_own() {
        // Cut down from a real appdetails answer, of an online game.
        let json = r#"{"name":"Scrolls","packages":[164609,131841,1234049],"package_groups":[
            {"name":"default","display_type":0,"subs":[{"packageid":164609},{"packageid":1234049}]},
            {"name":"Crowns","display_type":"1","subs":[{"packageid":131841}]}]}"#;
        let d = serde_json::from_str::<super::RawDetails>(json).unwrap().read(1);
        assert_eq!((d.package_id, d.editions), (Some(164609), vec![1234049]));
    }

    #[test]
    fn the_package_of_the_game_is_the_one_with_its_price() {
        let read = |json: &str| {
            let d = serde_json::from_str::<super::RawDetails>(json).unwrap().read(1);
            (d.package_id, d.editions)
        };
        // Cut down from real answers. A free pass for friends stands before the game.
        let two = r#"{"name":"Two","price_overview":{"initial":3999,"final":799},"package_groups":[{"name":"default","display_type":0,"subs":[
            {"packageid":1075472,"is_free_license":true,"price_in_cents_with_discount":0},{"packageid":500812,"is_free_license":false,"price_in_cents_with_discount":799}]}]}"#;
        assert_eq!(read(two), (Some(500812), vec![]));
        // The cheapest one can be an edition that has more in it.
        let four = r#"{"name":"Four","price_overview":{"initial":5999,"final":1199},"package_groups":[{"name":"default","display_type":0,"subs":[
            {"packageid":1134298,"price_in_cents_with_discount":1199},{"packageid":977591,"price_in_cents_with_discount":1499}]}]}"#;
        assert_eq!(read(four), (Some(1134298), vec![977591]));
        // A free game keeps its free license, and what is sold for it stands apart.
        let free = r#"{"name":"Free","is_free":true,"packages":[298963,54029],"package_groups":[{"name":"default","display_type":0,"subs":[
            {"packageid":298963,"is_free_license":true,"price_in_cents_with_discount":0},{"packageid":54029,"price_in_cents_with_discount":1399}]}]}"#;
        assert_eq!(read(free), (Some(298963), vec![54029]));
    }

    #[test]
    fn requirements_stand_apart_for_each_system() {
        let read = |json: &str| serde_json::from_str::<super::RawDetails>(json).unwrap().read(1).requirements;
        let text = |blocks: &[super::html::Block]| format!("{blocks:?}");
        // Cut down from real appdetails answers. The first game has a Linux build.
        let all = read(
            r#"{"name":"Farm","platforms":{"windows":true,"mac":true,"linux":true},
                "pc_requirements":{"minimum":"<strong>Minimum:</strong><br><ul class=\"bb_ul\"><li><strong>OS:</strong> Windows Vista or greater<br></li></ul>"},
                "mac_requirements":{"minimum":"<strong>Minimum:</strong><br><ul class=\"bb_ul\"><li><strong>OS:</strong> Mac OSX 10.10+<br></li></ul>"},
                "linux_requirements":{"minimum":"<strong>Minimum:</strong><br><ul class=\"bb_ul\"><li><strong>OS:</strong> Ubuntu 12.04 LTS<br></li></ul>","recommended":"<strong>Recommended:</strong><br><ul class=\"bb_ul\"><li><strong>OS:</strong> SteamOS</li></ul>"}}"#,
        );
        assert_eq!(all.iter().map(|r| r.system).collect::<Vec<_>>(), [super::System::Windows, super::System::Mac, super::System::Linux]);
        assert!(text(&all[2].minimum).contains("Ubuntu 12.04 LTS") && !text(&all[2].minimum).contains("Minimum"), "{all:?}");
        assert!(all[0].recommended.is_empty() && text(&all[2].recommended).contains("SteamOS"));
        // No Linux build: a list without a line, or no list at all.
        for linux in [r#"{"minimum":"<strong>Minimum:</strong><br><ul class=\"bb_ul\"></ul>"}"#, "[]"] {
            let some = read(&format!(r#"{{"name":"Game","platforms":{{"windows":true}},"pc_requirements":{{"minimum":"Any PC"}},"mac_requirements":[],"linux_requirements":{linux}}}"#));
            assert_eq!(some.iter().map(|r| r.system).collect::<Vec<_>>(), [super::System::Windows]);
        }
    }

    #[test]
    fn price_labels() {
        use super::Price;
        // Store queries send text but no currency code.
        let sale = Price { initial: Some(42990), final_: Some(17196), discount: 60, formatted: Some("171,96 zł".into()), formatted_initial: Some("429,90 zł".into()), ..Default::default() };
        assert_eq!((sale.label().as_str(), sale.original_label().as_deref()), ("171,96 zł", Some("429,90 zł")));
        let coded = Price { initial: Some(42990), final_: Some(17196), discount: 60, currency: "PLN".into(), ..Default::default() };
        assert_eq!((coded.label().as_str(), coded.original_label().as_deref()), ("171,96zł", Some("429,90zł")));
        assert_eq!(Price { final_: Some(0), ..Default::default() }.label(), "Free");
        assert_eq!(Price::default().label(), "");
    }

    #[test]
    fn store_item_rejects_non_http_images() {
        let item = super::Item::from(super::RawItem {
            id: 440,
            kind: 0,
            name: "TF2".into(),
            discount_percent: 0,
            original_price: None,
            final_price: None,
            currency: String::new(),
            header_image: "file://attacker/share/pwn.png".into(),
            large_capsule_image: Some("javascript:alert(1)".into()),
            windows_available: true,
        });
        assert!(item.header.starts_with("https://"));
        assert_eq!(item.large, None);
    }
}
