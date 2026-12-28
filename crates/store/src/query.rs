//! Store browsing with filters, via Steam's `IStoreQueryService` (the same
//! query engine the Steam store's search and category pages use).

use crate::{Price, Result, StoreClient};
use model::{AppId, Article};
use serde::Deserialize;
use serde::de::DeserializeOwned;

const ASSETS: &str = "https://shared.akamai.steamstatic.com/store_item_assets/";

/// Sort orders. Numbers are Steam's (found by probing the API).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Sort {
    #[default]
    Popular,
    TopSellers,
    MostPlayed,
    NewAndTrending,
    TopRated,
    Name,
    Oldest,
}

impl Sort {
    pub const ALL: [Sort; 7] = [Sort::Popular, Sort::TopSellers, Sort::MostPlayed, Sort::NewAndTrending, Sort::TopRated, Sort::Name, Sort::Oldest];
    fn id(self) -> i32 {
        match self {
            Sort::Name => 1,
            Sort::Oldest => 2,
            Sort::TopSellers => 10,
            Sort::Popular => 11,
            Sort::MostPlayed => 13,
            Sort::NewAndTrending => 20,
            Sort::TopRated => 21,
        }
    }
    /// English label (translate with i18n).
    pub fn label(self) -> &'static str {
        match self {
            Sort::Popular => "Popular",
            Sort::TopSellers => "Top sellers",
            Sort::MostPlayed => "Most played",
            Sort::NewAndTrending => "New & trending",
            Sort::TopRated => "Top rated",
            Sort::Name => "Name",
            Sort::Oldest => "Oldest first",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Filters {
    pub sort: Sort,
    pub tags: Vec<u32>,
    pub exclude_tags: Vec<u32>,
    /// In cents, in the store's currency. Steam's query has no such filter:
    /// use [`StoreClient::query_under`].
    pub max_price: Option<u32>,
    pub only_discounted: bool,
    pub only_free: bool,
    pub games: bool,
    pub dlc: bool,
    pub software: bool,
    pub demos: bool,
    pub soundtracks: bool,
    pub coming_soon: bool,
    /// Minimum review score (1-9; 6 = "Mostly positive" and up).
    pub min_review_score: Option<u32>,
    pub hidden_descriptors: Vec<u32>,
}

impl Default for Filters {
    fn default() -> Self {
        Self {
            sort: Sort::Popular,
            tags: Vec::new(),
            exclude_tags: Vec::new(),
            max_price: None,
            only_discounted: false,
            only_free: false,
            games: true,
            dlc: false,
            software: false,
            demos: false,
            soundtracks: false,
            coming_soon: false,
            min_review_score: None,
            hidden_descriptors: vec![3, 4],
        }
    }
}

/// How closely Steam tells when a game is due.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Due {
    #[default]
    Day,
    Month,
    Quarter,
    Year,
    /// Only the words of `release_text`.
    Words,
}

#[derive(Debug, Clone, Default)]
pub struct QueryItem {
    pub app_id: AppId,
    pub name: String,
    pub header: String,
    /// 616x353.
    pub capsule: Option<String>,
    /// 231x87, and the tall one of the front page, 374x448.
    pub small: Option<String>,
    pub tall: Option<String>,
    /// The small square one, as in the library.
    pub icon: Option<String>,
    pub price: Price,
    pub formatted_price: Option<String>,
    /// The price before the discount, as Steam formats it (sales only).
    pub formatted_original: Option<String>,
    pub package_id: Option<u32>,
    pub giftable: bool,
    pub review_label: Option<String>,
    pub review_percent: u32,
    pub review_score: u32,
    /// How many reviews.
    pub review_count: u64,
    pub platforms: (bool, bool, bool),
    /// Release date (unix seconds in the time of Steam's store, see [`pacific`]), 0 if unknown.
    pub released: u64,
    /// Steam's top user tags (ids), most applied first.
    pub tags: Vec<u32>,
    /// Not out yet.
    pub coming_soon: bool,
    /// When an unreleased game is due, as Steam shows it ("Q1 2027",
    /// "Dec 2026", "To be announced"); empty if released.
    pub release_text: String,
    /// What of `released` holds for an unreleased game.
    pub due: Due,
    pub is_free: bool,
    /// Its demo, if it has one.
    pub demo: Option<AppId>,
    /// Steam's number for what it is: 0 a game, 1 a demo, 4 an add-on, 11 a soundtrack.
    pub kind: u32,
    /// It can be played in virtual reality; `Some(true)`: only there.
    pub vr: Option<bool>,
    /// When the discount ends (unix seconds, 0 = no end date or no discount).
    pub discount_ends: u64,
}

/// As many tags as Steam gives a game.
pub(crate) const ALL_TAGS: u32 = 20;
/// The tag "Early Access".
const EARLY_ACCESS: u32 = 493;

/// The first twelve of all tags of a game. One in early access that has not
/// got the tag for it from its players begins with it, as on Steam's pages.
pub(crate) fn tags(early: bool, mut tags: Vec<u32>) -> Vec<u32> {
    if early && !tags.contains(&EARLY_ACCESS) {
        tags.insert(0, EARLY_ACCESS);
    }
    tags.truncate(12);
    tags
}

/// Unix seconds moved to the time of the Pacific coast, where Steam's store
/// takes the day of a release from. Many games come out in the first hour of a
/// day there, so summer time counts: from the second Sunday of March to the
/// first of November, until 2006 from the first of April to the last of October.
fn pacific(t: u64) -> u64 {
    let winter = t.saturating_sub(8 * 3600);
    let (year, month, day) = ymd(winter);
    // The date of the last Sunday, 0 or less when it was in the month before.
    let sunday = i64::from(day) - (winter / 86_400 + 4) as i64 % 7;
    let summer = match month {
        3 => year >= 2007 && sunday >= 8,
        4 => year >= 2007 || sunday >= 1,
        5..=9 => true,
        10 => year >= 2007 || sunday < 25,
        11 => year >= 2007 && sunday < 1,
        _ => false,
    };
    if summer { winter + 3600 } else { winter }
}

/// The query's price filter. Steam ignores fields it doesn't know.
fn price_filters(f: &Filters) -> serde_json::Map<String, serde_json::Value> {
    let mut price = serde_json::Map::new();
    if f.only_discounted {
        price.insert("min_discount_percent".into(), 1.into());
    }
    if f.only_free {
        price.insert("only_free_items".into(), true.into());
    }
    price
}

impl StoreClient {
    /// One page of results and the total number of matches.
    pub async fn query(&self, f: &Filters, start: u32, count: u32) -> Result<(Vec<QueryItem>, u64)> {
        let mut filters = serde_json::json!({
            "released_only": !f.coming_soon,
            "coming_soon_only": f.coming_soon,
            "type_filters": {
                "include_games": f.games,
                "include_dlc": f.dlc,
                "include_software": f.software,
                "include_demos": f.demos,
                "include_soundtracks": f.soundtracks,
            },
            "content_descriptors_excluded": f.hidden_descriptors.iter().copied().filter(|d| !crate::browse::is_pseudo_descriptor(*d)).collect::<Vec<_>>(),
        });
        if !f.tags.is_empty() {
            filters["tagids_must_match"] = f.tags.iter().map(|t| serde_json::json!({ "tagids": [t] })).collect();
        }
        if !f.exclude_tags.is_empty() {
            filters["tagids_exclude"] = serde_json::json!(f.exclude_tags);
        }
        let price = price_filters(f);
        if !price.is_empty() {
            filters["price_filters"] = price.into();
        }
        if let Some(min) = f.min_review_score {
            filters["review_score_filter"] = serde_json::json!({ "review_score_min": min });
        }
        let input = serde_json::json!({
            "query_name": "Aurora",
            "query": { "start": start, "count": count, "sort": f.sort.id(), "filters": filters },
            "context": { "language": self.language, "country_code": self.country.to_uppercase() },
            "data_request": { "include_basic_info": true, "include_assets": true, "include_reviews": true, "include_platforms": true, "include_release": true, "include_tag_count": ALL_TAGS }
        });
        let resp: Envelope = self
            .http
            .get("https://api.steampowered.com/IStoreQueryService/Query/v1/")
            .query(&[("input_json", input.to_string())])
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        let total = resp.response.metadata.map(|m| m.total_matching_records).unwrap_or(0);
        Ok((resp.response.store_items.into_iter().filter(|i| i.appid != 0).map(QueryItem::from).collect(), total))
    }
}

/// How many results [`StoreClient::query_under`] looks through at once, and
/// how many times it asks for more before it returns what it has.
const SCAN: u32 = 200;
const MAX_SCANS: u32 = 8;

/// The games in `items` that cost at most `max`, with their place in the
/// list, up to `count`; and where to go on after them.
fn take_under(items: Vec<QueryItem>, max: u32, start: u32, count: usize) -> (Vec<QueryItem>, u32) {
    let mut next = start + items.len() as u32;
    let mut out = Vec::new();
    for (i, item) in items.into_iter().enumerate() {
        if item.is_free || item.price.final_.is_some_and(|p| p <= max.into()) {
            out.push(item);
            if out.len() == count {
                next = start + i as u32 + 1;
                break;
            }
        }
    }
    (out, next)
}

impl StoreClient {
    /// Up to `count` results within `f.max_price`, from place `start` in the
    /// full list, and where the next page starts (`None` at the end). Steam
    /// can't filter by price, so this reads on until the page is full.
    pub async fn query_under(&self, f: &Filters, start: u32, count: u32) -> Result<(Vec<QueryItem>, Option<u32>)> {
        let max = f.max_price.unwrap_or(u32::MAX);
        let (mut out, mut at) = (Vec::new(), start);
        for _ in 0..MAX_SCANS {
            let (items, total) = self.query(f, at, SCAN).await?;
            if items.is_empty() {
                return Ok((out, None));
            }
            // Steam can leave items out of a page, so count what was asked for.
            let end = at + SCAN;
            let got = items.len() as u32;
            let (found, next) = take_under(items, max, at, count as usize - out.len());
            out.extend(found);
            at = if next == at + got { end } else { next };
            if u64::from(at) >= total {
                return Ok((out, None));
            }
            if out.len() == count as usize {
                break;
            }
        }
        Ok((out, Some(at)))
    }

    /// Steam's answer about apps, packages or bundles (`ids`), with the parts
    /// that `data` names.
    pub(crate) async fn get_items<T: DeserializeOwned>(&self, ids: serde_json::Value, data: serde_json::Value) -> Result<Vec<T>> {
        let input = serde_json::json!({
            "ids": ids,
            "context": { "language": self.language, "country_code": self.country.to_uppercase() },
            "data_request": data,
        });
        let request = self.http.get("https://api.steampowered.com/IStoreBrowseService/GetItems/v1/").query(&[("input_json", input.to_string())]);
        let resp: GetItems<T> = request.send().await?.error_for_status()?.json().await?;
        Ok(resp.response.store_items)
    }

    /// Cards (price, art, reviews) for specific apps, e.g. a wishlist.
    pub async fn items(&self, ids: &[AppId]) -> Result<Vec<QueryItem>> {
        let mut out = Vec::new();
        for chunk in ids.chunks(100) {
            let ids = chunk.iter().map(|id| serde_json::json!({ "appid": id })).collect();
            let data = serde_json::json!({ "include_basic_info": true, "include_assets": true, "include_reviews": true, "include_platforms": true, "include_release": true, "include_tag_count": ALL_TAGS });
            let found: Vec<RawItem> = self.get_items(ids, data).await?;
            out.extend(found.into_iter().filter(|i| i.appid != 0).map(QueryItem::from));
        }
        Ok(out)
    }

    /// The name, the header art and the apps of each article (a line of the cart is one).
    pub async fn articles(&self, articles: &[Article]) -> Result<Vec<(Article, String, String, Vec<AppId>)>> {
        let found: Vec<RawArticle> = self.get_items(articles.iter().map(id_of).collect(), serde_json::json!({ "include_assets": true })).await?;
        Ok(found.into_iter().map(named).collect())
    }
}

/// How a request names an article.
pub(crate) fn id_of(article: &Article) -> serde_json::Value {
    match article {
        Article::Package(id) => serde_json::json!({ "packageid": id }),
        Article::Bundle(id) => serde_json::json!({ "bundleid": id }),
    }
}

/// The article in an answer: type 1 is a package, 2 a bundle.
pub(crate) fn article(item_type: u32, id: u32) -> Article {
    if item_type == 2 { Article::Bundle(id) } else { Article::Package(id) }
}

/// The address of a picture; Steam names the folder and the file apart.
pub(crate) fn picture(folder: &str, file: &str) -> String {
    format!("{ASSETS}{}", folder.replace("${FILENAME}", file))
}

fn named(i: RawArticle) -> (Article, String, String, Vec<AppId>) {
    let id = if i.id != 0 { i.id } else { i.packageid };
    let art = i
        .assets
        .as_ref()
        .and_then(|a| Some(picture(a.asset_url_format.as_deref()?, a.header.as_deref()?)))
        .unwrap_or_else(|| model::art::header(i.included_appids.first().copied().unwrap_or(0)));
    (article(i.item_type, id), i.name, art, i.included_appids)
}

#[derive(Deserialize)]
struct GetItems<T> {
    response: Found<T>,
}

#[derive(Deserialize)]
struct Found<T> {
    #[serde(default = "Vec::new")]
    store_items: Vec<T>,
}

#[derive(Deserialize)]
struct RawArticle {
    #[serde(default)]
    item_type: u32,
    /// Steam answers with the package id in `id` (older answers: `packageid`).
    #[serde(default)]
    id: u32,
    #[serde(default)]
    packageid: u32,
    #[serde(default)]
    name: String,
    assets: Option<RawAssets>,
    #[serde(default)]
    included_appids: Vec<AppId>,
}

impl From<RawItem> for QueryItem {
    fn from(i: RawItem) -> Self {
        let asset = |file: &Option<String>| -> Option<String> {
            Some(picture(i.assets.as_ref()?.asset_url_format.as_deref()?, file.as_deref()?))
        };
        let assets = i.assets.as_ref();
        let header = assets.and_then(|a| asset(&a.header)).unwrap_or_else(|| model::art::header(i.appid));
        let picture = |of: fn(&RawAssets) -> &Option<String>| assets.and_then(|a| asset(of(a)));
        let (capsule, small, tall) = (picture(|a| &a.main_capsule), picture(|a| &a.small_capsule), picture(|a| &a.hero_capsule));
        let bpo = i.best_purchase_option;
        let parse = |s: &Option<String>| s.as_deref().and_then(|v| v.parse::<u64>().ok());
        let (final_, initial, discount) = match &bpo {
            Some(b) => (parse(&b.final_price_in_cents), parse(&b.original_price_in_cents), b.discount_pct.unwrap_or(0)),
            None => (i.is_free.unwrap_or(false).then_some(0), None, 0),
        };
        let reviews = i.reviews.and_then(|r| r.summary_filtered);
        let vr = i.platforms.as_ref().map(|p| &p.vr_support).filter(|vr| vr.vrhmd || vr.vrhmd_only).map(|vr| vr.vrhmd_only);
        QueryItem {
            app_id: i.appid,
            name: i.name,
            header,
            capsule,
            small,
            tall,
            icon: assets.and_then(|a| a.community_icon.as_deref()).map(|hash| model::art::icon(i.appid, hash)),
            price: Price {
                initial: initial.or(final_),
                final_,
                discount,
                currency: String::new(),
                formatted: bpo.as_ref().and_then(|b| b.formatted_final_price.clone()),
                formatted_initial: bpo.as_ref().and_then(|b| b.formatted_original_price.clone()),
                lowest: bpo.as_ref().and_then(|b| b.lowest.told(b.discount_pct.unwrap_or(0).into(), &b.formatted_final_price)),
            },
            formatted_price: bpo.as_ref().and_then(|b| b.formatted_final_price.clone()),
            formatted_original: bpo.as_ref().filter(|b| b.discount_pct.unwrap_or(0) > 0).and_then(|b| b.formatted_original_price.clone()),
            package_id: bpo.as_ref().and_then(|b| b.packageid),
            giftable: bpo.as_ref().and_then(|b| b.user_can_purchase_as_gift).unwrap_or(false),
            discount_ends: bpo.as_ref().filter(|b| b.discount_pct.unwrap_or(0) > 0).map_or(0, |b| sale_end(&b.active_discounts)),
            review_label: reviews.as_ref().map(|r| r.review_score_label.clone()).filter(|l| !l.is_empty()),
            review_percent: reviews.as_ref().map(|r| r.percent_positive).unwrap_or(0),
            review_score: reviews.as_ref().map(|r| r.review_score).unwrap_or(0),
            review_count: reviews.as_ref().map(|r| r.review_count).unwrap_or(0),
            platforms: i.platforms.map(|p| (p.windows, p.mac, p.steamos_linux)).unwrap_or((true, false, false)),
            released: i.release.as_ref().and_then(|r| r.steam_release_date.or(r.original_release_date)).map_or(0, pacific),
            tags: tags(i.is_early_access, i.tagids),
            coming_soon: i.release.as_ref().and_then(|r| r.is_coming_soon).unwrap_or(false),
            release_text: i.release.as_ref().filter(|r| r.is_coming_soon == Some(true)).map(release_text).unwrap_or_default(),
            due: i.release.as_ref().map(due).unwrap_or_default(),
            is_free: i.is_free.unwrap_or(false),
            demo: i.related_items.and_then(|r| r.demo_appid.first().copied()),
            kind: i.kind,
            vr,
        }
    }
}

#[derive(Deserialize)]
struct Envelope {
    response: RawResponse,
}

#[derive(Deserialize)]
struct RawResponse {
    metadata: Option<RawMeta>,
    #[serde(default)]
    store_items: Vec<RawItem>,
}

#[derive(Deserialize)]
struct RawMeta {
    #[serde(default)]
    total_matching_records: u64,
}

#[derive(Deserialize)]
pub(crate) struct RawItem {
    #[serde(default)]
    appid: AppId,
    #[serde(default, rename = "type")]
    kind: u32,
    #[serde(default)]
    name: String,
    assets: Option<RawAssets>,
    best_purchase_option: Option<RawPurchase>,
    reviews: Option<RawReviews>,
    platforms: Option<RawPlatforms>,
    release: Option<RawRelease>,
    #[serde(default)]
    tagids: Vec<u32>,
    #[serde(default)]
    is_early_access: bool,
    is_free: Option<bool>,
    related_items: Option<RawRelated>,
}

#[derive(Deserialize)]
struct RawRelease {
    steam_release_date: Option<u64>,
    original_release_date: Option<u64>,
    is_coming_soon: Option<bool>,
    custom_release_date_message: Option<String>,
    coming_soon_display: Option<String>,
}

fn due(r: &RawRelease) -> Due {
    let told = r.custom_release_date_message.as_deref().is_some_and(|m| !m.trim().is_empty());
    match r.coming_soon_display.as_deref().unwrap_or("date_full") {
        _ if told || r.steam_release_date.unwrap_or(0) == 0 => Due::Words,
        "date_year" => Due::Year,
        "date_quarter" => Due::Quarter,
        "date_month" => Due::Month,
        "text_comingsoon" | "text_tba" => Due::Words,
        _ => Due::Day,
    }
}

/// An unreleased game's due date the way Steam words it.
fn release_text(r: &RawRelease) -> String {
    if let Some(m) = r.custom_release_date_message.as_deref().filter(|m| !m.trim().is_empty()) {
        return m.trim().to_string();
    }
    let Some(t) = r.steam_release_date.filter(|t| *t > 0) else { return "Coming soon".into() };
    let (y, m, d) = ymd(pacific(t));
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let month = MONTHS[(m as usize).saturating_sub(1).min(11)];
    match r.coming_soon_display.as_deref().unwrap_or("date_full") {
        "date_year" => y.to_string(),
        "date_quarter" => format!("Q{} {y}", (m - 1) / 3 + 1),
        "date_month" => format!("{month} {y}"),
        "text_comingsoon" => "Coming soon".into(),
        "text_tba" => "To be announced".into(),
        _ => format!("{d} {month} {y}"),
    }
}

/// Unix seconds to (year, month, day) in UTC.
fn ymd(t: u64) -> (i64, u32, u32) {
    // Howard Hinnant's days-to-civil.
    let z = (t / 86_400) as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let y = yoe + era * 400 + i64::from(m <= 2);
    (y, m, d)
}

#[cfg(test)]
mod release_tests {
    use super::{Due, RawRelease, due, pacific, release_text, ymd};
    fn r(t: u64, display: &str, msg: Option<&str>) -> RawRelease {
        RawRelease { steam_release_date: Some(t), original_release_date: None, is_coming_soon: Some(true), custom_release_date_message: msg.map(String::from), coming_soon_display: Some(display.into()) }
    }
    #[test]
    fn words_due_dates_like_steam() {
        assert_eq!(ymd(1_700_000_000), (2023, 11, 14));
        assert_eq!(release_text(&r(1_700_000_000, "date_full", None)), "14 Nov 2023");
        assert_eq!(release_text(&r(1_700_000_000, "date_month", None)), "Nov 2023");
        assert_eq!(release_text(&r(1_700_000_000, "date_quarter", None)), "Q4 2023");
        assert_eq!(release_text(&r(1_700_000_000, "date_year", None)), "2023");
        assert_eq!(release_text(&r(1_700_000_000, "date_full", Some("Early 2027"))), "Early 2027");
        assert_eq!(release_text(&r(0, "date_full", None)), "Coming soon");
        let kind = |display, message| due(&r(1_700_000_000, display, message));
        assert_eq!(["date_full", "date_month", "date_quarter", "date_year", "text_tba"].map(|d| kind(d, None)), [Due::Day, Due::Month, Due::Quarter, Due::Year, Due::Words]);
        assert_eq!([kind("date_full", Some("Early 2027")), due(&r(0, "date_full", None))], [Due::Words; 2]);
        // The night of the 15th in Europe is the evening of the 14th at Steam.
        assert_eq!(release_text(&r(1_799_978_400, "date_full", None)), "14 Jan 2027");
    }

    #[test]
    fn a_release_has_the_day_of_the_pacific_coast() {
        // Portal and Clair Obscur came out in the first minute of a summer day, Cyberpunk 2077 on a winter afternoon.
        assert_eq!([1_191_999_660, 1_745_478_027, 1_607_558_400].map(|t| ymd(pacific(t))), [(2007, 10, 10), (2025, 4, 24), (2020, 12, 9)]);
        // 23:30 in winter time belongs to the next day while it is summer time.
        let day = |t: u64| ymd(pacific(t)).2;
        // 7 and 8 March, 31 October and 1 November 2026.
        assert_eq!([1_772_955_000, 1_773_041_400, 1_793_518_200, 1_793_604_600].map(day), [7, 9, 1, 1]);
        // 1 and 2 April, 28 and 29 October 2006.
        assert_eq!([1_143_963_000, 1_144_049_400, 1_162_107_000, 1_162_193_400].map(day), [1, 3, 29, 29]);
        assert_eq!(pacific(0), 0);
    }
}

#[derive(Deserialize)]
struct RawRelated {
    #[serde(default)]
    demo_appid: Vec<AppId>,
}

#[derive(Deserialize)]
struct RawAssets {
    asset_url_format: Option<String>,
    header: Option<String>,
    community_icon: Option<String>,
    main_capsule: Option<String>,
    small_capsule: Option<String>,
    hero_capsule: Option<String>,
}

#[derive(Deserialize)]
struct RawPurchase {
    packageid: Option<u32>,
    final_price_in_cents: Option<String>,
    original_price_in_cents: Option<String>,
    discount_pct: Option<u8>,
    formatted_final_price: Option<String>,
    formatted_original_price: Option<String>,
    user_can_purchase_as_gift: Option<bool>,
    #[serde(flatten)]
    lowest: RawLowest,
    #[serde(default)]
    active_discounts: Vec<RawDiscount>,
}

/// The lowest price of the last 30 days, and whether it stands in the place of the percentage.
#[derive(Deserialize, Default)]
#[serde(default)]
pub(crate) struct RawLowest {
    hide_discount_pct_for_compliance: bool,
    formatted_lowest_recent_price: Option<String>,
}

impl RawLowest {
    /// See [`Price::lowest`]. `now` is the price itself.
    pub(crate) fn told(&self, discount: u32, now: &Option<String>) -> Option<String> {
        let hidden = self.hide_discount_pct_for_compliance && discount > 0;
        hidden.then(|| self.formatted_lowest_recent_price.clone().or(now.clone())).flatten()
    }
}

#[derive(Deserialize)]
pub(crate) struct RawDiscount {
    discount_end_date: Option<u64>,
}

/// When the first of these discounts ends, 0 if none has a date.
pub(crate) fn sale_end(discounts: &[RawDiscount]) -> u64 {
    discounts.iter().filter_map(|d| d.discount_end_date).filter(|d| *d > 0).min().unwrap_or(0)
}

#[derive(Deserialize)]
struct RawReviews {
    summary_filtered: Option<RawSummary>,
}

#[derive(Deserialize)]
struct RawSummary {
    #[serde(default)]
    percent_positive: u32,
    #[serde(default)]
    review_score: u32,
    #[serde(default)]
    review_score_label: String,
    #[serde(default)]
    review_count: u64,
}

#[derive(Deserialize)]
struct RawPlatforms {
    #[serde(default)]
    windows: bool,
    #[serde(default)]
    mac: bool,
    #[serde(default)]
    steamos_linux: bool,
    #[serde(default)]
    vr_support: RawVr,
}

#[derive(Deserialize, Default)]
struct RawVr {
    #[serde(default)]
    vrhmd: bool,
    #[serde(default)]
    vrhmd_only: bool,
}

#[cfg(test)]
mod package_tests {
    use super::*;

    #[test]
    fn an_item_says_what_it_is_and_whether_it_is_for_a_headset() {
        // Cut down from the answers for a soundtrack, for SUPERHOT VR and for one that has both.
        let read = |json: &str| QueryItem::from(serde_json::from_str::<RawItem>(json).unwrap());
        let music = read(r#"{"appid":1,"type":11,"platforms":{"windows":true,"vr_support":{}}}"#);
        assert_eq!((music.kind, music.vr), (11, None));
        assert_eq!(read(r#"{"appid":1,"platforms":{"windows":true,"vr_support":{"vrhmd":true,"vrhmd_only":true}}}"#).vr, Some(true));
        assert_eq!(read(r#"{"appid":1,"platforms":{"windows":true,"vr_support":{"vrhmd":true}}}"#).vr, Some(false));
    }

    #[test]
    fn only_free_items_are_free() {
        // Trimmed from a real IStoreBrowseService/GetItems answer (country KZ).
        let json = r#"{"response":{"store_items":[{"appid":4165890,"type":10,"name":"Steam Frame"},{"appid":570,"type":0,"name":"Dota 2","is_free":true}]}}"#;
        let r: GetItems<RawItem> = serde_json::from_str(json).unwrap();
        let labels: Vec<String> = r.response.store_items.into_iter().map(|i| QueryItem::from(i).price.label()).collect();
        assert_eq!(labels, ["", "Free"]);
    }

    #[test]
    fn early_access_comes_first_unless_players_gave_the_tag() {
        let tags = |early: bool, ids: Vec<u32>| QueryItem::from(serde_json::from_value::<RawItem>(serde_json::json!({ "appid": 1, "is_early_access": early, "tagids": ids })).unwrap()).tags;
        // Bodycam, and ARK: Survival Ascended, which has it among the last of its tags.
        assert_eq!(tags(true, vec![1663, 4175]), [493, 1663, 4175]);
        let mut all: Vec<u32> = (1..20).collect();
        all.push(493);
        assert_eq!(tags(true, all), (1..13).collect::<Vec<_>>());
        assert_eq!(tags(false, vec![19]), [19]);
    }

    #[test]
    fn price_limit_keeps_affordable_games_and_the_place_to_go_on() {
        let item = |id: u32, cents: Option<u32>| {
            let bpo = cents.map(|c| serde_json::json!({ "final_price_in_cents": c.to_string() }));
            QueryItem::from(serde_json::from_value::<RawItem>(serde_json::json!({ "appid": id, "name": "", "is_free": cents.is_none(), "best_purchase_option": bpo })).unwrap())
        };
        let items = || vec![item(1, Some(499)), item(2, Some(1999)), item(3, None), item(4, Some(500)), item(5, Some(501))];
        let ids = |v: &[QueryItem]| v.iter().map(|i| i.app_id).collect::<Vec<_>>();
        let (found, next) = take_under(items(), 500, 200, 48);
        assert_eq!((ids(&found), next), (vec![1, 3, 4], 205));
        // Full after two: the next page starts right after the second one.
        let (found, next) = take_under(items(), 500, 200, 2);
        assert_eq!((ids(&found), next), (vec![1, 3], 203));
    }

    #[test]
    fn discounted_only_uses_steams_field() {
        let f = Filters { only_discounted: true, ..Default::default() };
        assert_eq!(serde_json::Value::from(price_filters(&f)), serde_json::json!({ "min_discount_percent": 1 }));
    }

    #[test]
    fn keeps_steams_price_text() {
        // Trimmed from a real IStoreQueryService/Query answer (country PL).
        let json = r#"{"response":{"store_items":[{"appid":1326470,"name":"Sons Of The Forest","best_purchase_option":{"packageid":463209,"final_price_in_cents":"3752","original_price_in_cents":"13899","formatted_final_price":"37,52 zł","formatted_original_price":"138,99 zł","discount_pct":73}}]}}"#;
        let r: Envelope = serde_json::from_str(json).unwrap();
        let q = QueryItem::from(r.response.store_items.into_iter().next().unwrap());
        assert_eq!((q.price.label().as_str(), q.price.original_label().as_deref()), ("37,52 zł", Some("138,99 zł")));
    }

    #[test]
    fn reads_the_articles_of_a_cart() {
        // Trimmed from a real IStoreBrowseService/GetItems answer.
        let json = r#"{"response":{"store_items":[
            {"item_type":1,"id":244390,"success":1,"name":"Rust","appid":252490,"included_appids":[252490],"best_purchase_option":{"packageid":244390}},
            {"item_type":2,"id":32470,"success":1,"name":"Cyberpunk 2077: Ultimate Edition","included_appids":[1091500,2138330],
             "assets":{"asset_url_format":"steam/bundles/32470/x/${FILENAME}?t=1","header":"y/header_ratio.jpg"}}]}}"#;
        let r: GetItems<RawArticle> = serde_json::from_str(json).unwrap();
        let mut found = r.response.store_items.into_iter().map(named);
        assert_eq!(found.next(), Some((Article::Package(244390), "Rust".into(), model::art::header(252490), vec![252490])));
        let picture = format!("{ASSETS}steam/bundles/32470/x/y/header_ratio.jpg?t=1");
        assert_eq!(found.next(), Some((Article::Bundle(32470), "Cyberpunk 2077: Ultimate Edition".into(), picture, vec![1091500, 2138330])));
        // Steam leaves the list out when it knows none of them.
        assert!(serde_json::from_str::<GetItems<RawArticle>>(r#"{"response":{}}"#).unwrap().response.store_items.is_empty());
    }
}
