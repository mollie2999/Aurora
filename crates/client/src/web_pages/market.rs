//! The Community Market: its front page, a search, and the page of an item.

use super::{Answers, answer, number, rows, text};
use crate::market::{Web, embedded, ladder, query_action};
use model::AppId;
use serde_json::{Value, json};
use std::collections::BTreeMap;

/// A game in the row "Filter by game".
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MarketGame {
    pub app_id: AppId,
    pub name: String,
    /// Its cover and its small picture.
    pub cover: Option<String>,
    pub icon: Option<String>,
}

/// A kind of item as a card shows it, with the cheapest offer.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Good {
    pub app_id: AppId,
    pub game: String,
    pub game_icon: Option<String>,
    pub hash_name: String,
    pub name: String,
    pub kind: String,
    /// The colors of its name and of its card, as six hex digits.
    pub color: String,
    pub icon: String,
    pub for_sale: u64,
    pub price: String,
}

#[derive(Debug, Clone, Default)]
pub struct Front {
    pub games: Vec<MarketGame>,
    /// Items that sell well now, by game.
    pub shelves: Vec<Vec<Good>>,
    /// Backgrounds and emoticons of the Steam community.
    pub community: Vec<Good>,
}

/// One search. `sort` and `up` are Steam's numbers for the order: 5 featured,
/// 4 popular, 3 price, 2 quantity, 1 name.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Query {
    /// 0: every game.
    pub app_id: AppId,
    pub text: String,
    pub descriptions: bool,
    pub sort: u8,
    pub up: bool,
    /// Chosen tags by their group.
    pub tags: BTreeMap<String, Vec<String>>,
    /// The least and the most it may cost in cents (0: any).
    pub price: (u64, u64),
    pub currency: i32,
    pub start: u32,
    pub language: String,
}

impl Default for Query {
    fn default() -> Self {
        Self { app_id: 0, text: String::new(), descriptions: false, sort: 5, up: false, tags: BTreeMap::new(), price: (0, 0), currency: 1, start: 0, language: String::new() }
    }
}

/// A group of tags that a game's items can be filtered by.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Facet {
    pub name: String,
    pub label: String,
    /// The tag, its name, how many offers have it.
    pub tags: Vec<(String, String, u64)>,
}

#[derive(Debug, Clone, Default)]
pub struct Found {
    pub goods: Vec<Good>,
    pub total: u64,
    /// The currency of the prices: the account's, or what Steam gives somebody
    /// signed out, whatever was asked for. 0: there are none.
    pub currency: i32,
    /// Only with the first page of a game: its groups of tags.
    pub facets: Vec<Facet>,
    /// Every game that has something to sell, with the first page.
    pub games: Vec<MarketGame>,
}

/// One item that somebody sells.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Offer {
    pub id: u64,
    pub name: String,
    pub kind: String,
    pub color: String,
    pub icon: String,
    pub price: String,
    /// What sets this one apart, as name and value ("Wear", "0.59").
    pub notes: Vec<(String, String)>,
}

#[derive(Debug, Clone, Default)]
pub struct Listing {
    pub offers: Vec<Offer>,
    pub total: u64,
}

/// The same item in another state, with its own price.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Variant {
    pub hash_name: String,
    pub label: String,
    pub price: String,
    /// Steam's tags for what it is ("normal", "strange") and for how worn it
    /// is ("WearCategory2"). Empty for games without them.
    pub quality: String,
    pub wear: String,
    /// All of its tags, as group and value.
    pub filters: Vec<(String, String)>,
}

/// Whose offers to ask for. Steam lists the offers of every state of an item
/// under the name of the group: `filters` picks the ones of one state.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct Stall {
    pub app_id: AppId,
    pub name: String,
    pub filters: Vec<(String, String)>,
    /// The names of what sets an offer apart, by Steam's number.
    pub notes: Vec<(u64, String)>,
}

/// What people ask and offer: prices in cents, best first, each with its count.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Book {
    pub currency: i32,
    pub sell: Vec<(u64, u64)>,
    pub buy: Vec<(u64, u64)>,
    pub sellers: u64,
    pub buyers: u64,
}

#[derive(Debug, Clone, Default)]
pub struct ItemPage {
    pub good: Good,
    /// Its name without the state it is in.
    pub title: String,
    /// Where its offers are.
    pub stall: Stall,
    pub large_icon: String,
    /// The lines of its description: text or HTML, and its color.
    pub lines: Vec<(String, String)>,
    /// Its tags as group and name.
    pub tags: Vec<(String, String)>,
    /// Every copy is the same: there is a book of orders and no list of offers.
    pub commodity: bool,
    pub variants: Vec<Variant>,
    pub book: Option<Book>,
    pub currency: i32,
    /// Median price by hour or day: time, price, how many were sold.
    pub history: Vec<(u64, f64, u32)>,
    /// The offers in the page itself: those of all states together, or none.
    pub listing: Listing,
}

fn color(v: &Value, key: &str) -> String {
    text(v, key).trim_start_matches('#').to_owned()
}

fn read_good(v: &Value) -> Good {
    let d = &v["asset_description"];
    Good {
        app_id: number(&v["app"], "appid") as AppId,
        game: text(&v["app"], "strName"),
        game_icon: super::web_picture(&text(&v["app"], "strIcon")),
        hash_name: text(v, "strHash"),
        name: [text(d, "market_name"), text(d, "name")].into_iter().find(|n| !n.is_empty()).unwrap_or_else(|| text(v, "strHash")),
        kind: text(d, "type"),
        color: color(d, "name_color"),
        icon: text(d, "icon_url"),
        for_sale: number(v, "cSellOrders"),
        price: text(v, "strMinSellSubtotal"),
    }
}

/// The goods of a list that is kept page by page.
fn first_page(v: &Value) -> &Value {
    &v["pages"][0]
}

fn read_goods(v: &Value) -> Vec<Good> {
    rows(&v["results"]).iter().map(read_good).filter(|g| !g.hash_name.is_empty()).collect()
}

/// The cover and the small picture of a game among its files.
fn pictures(app: AppId, assets: &Value) -> (Option<String>, Option<String>) {
    let file = text(assets, "library_capsule");
    let cover = Some(text(assets, "asset_url_format").replace("${FILENAME}", &file)).filter(|p| !file.is_empty() && p.starts_with("steam/")).map(|p| format!("https://shared.fastly.steamstatic.com/store_item_assets/{p}"));
    let hash = Some(text(assets, "community_icon")).filter(|h| !h.is_empty() && h.chars().all(|c| c.is_ascii_hexdigit()));
    (cover, hash.map(|h| format!("https://shared.fastly.steamstatic.com/community_assets/images/apps/{app}/{h}.jpg")))
}

/// The games whose pictures the page asked for, in their order there.
fn read_games(all: &Answers) -> Vec<MarketGame> {
    let of = |key: &Value| key[1].as_str()?.strip_prefix("app_")?.parse().ok();
    let mut out: Vec<MarketGame> = Vec::new();
    for (key, data) in all.iter().filter(|(key, _)| key[0] == "StoreItem" && key[2] == "include_assets") {
        let Some(app_id) = of(key) else { continue };
        // Its name stands in the answer to the other question about it.
        let other = all.iter().find(|(k, _)| k[0] == "StoreItem" && k[1] == key[1] && k[2] == "default_info").map_or(&Value::Null, |a| &a.1);
        let name = [text(data, "name"), text(other, "name")].into_iter().find(|n| !n.is_empty()).unwrap_or_default();
        if !name.is_empty() && out.iter().all(|g| g.app_id != app_id) {
            let (cover, icon) = pictures(app_id, data);
            out.push(MarketGame { app_id, name, cover, icon });
        }
    }
    out
}

pub(super) fn read_front(all: &Answers) -> Result<Front, String> {
    let mut front = Front { games: read_games(all), ..Default::default() };
    for (key, data) in all.iter().filter(|(key, _)| key[0] == "market_search") {
        let goods = read_goods(first_page(data));
        if key[1]["filters"].is_object() {
            front.community = goods;
        } else if !goods.is_empty() {
            front.shelves.push(goods);
        }
    }
    if front.shelves.is_empty() && front.games.is_empty() { Err("Steam didn't send this page".into()) } else { Ok(front) }
}

fn read_facets(v: &Value) -> Vec<Facet> {
    let Some(groups) = v.as_object() else { return Vec::new() };
    let tags = |g: &Value| g["tags"].as_object().map(|t| t.iter().map(|(tag, v)| (tag.clone(), text(v, "localized_name"), number(v, "matches"))).collect()).unwrap_or_default();
    groups.iter().map(|(name, g)| Facet { name: name.clone(), label: text(g, "localized_name"), tags: tags(g) }).filter(|f| !f.tags.is_empty()).collect()
}

/// Steam's number for the order that the search begins with.
const FEATURED: u8 = 5;

fn search_args(q: &Query) -> Value {
    let mut price = json!({ "eCurrency": q.currency });
    if q.price.0 > 0 {
        price["unMin"] = q.price.0.into();
    }
    if q.price.1 > 0 {
        price["unMax"] = q.price.1.into();
    }
    let mut args = json!({ "filters": q.tags, "price": price, "accessoryFilters": {}, "start": q.start });
    if q.app_id != 0 {
        args["appid"] = q.app_id.into();
    }
    // Without an order Steam puts what sells best first. It wants one for all games together.
    if q.sort != FEATURED || q.app_id == 0 {
        args["sort"] = q.sort.into();
        args["direction"] = (if q.up { 1 } else { 2 }).into();
    }
    if !q.text.trim().is_empty() {
        args["strQuery"] = q.text.trim().into();
        args["bSearchDescriptions"] = q.descriptions.into();
    }
    args
}

pub(super) async fn search(web: &Web, q: &Query) -> Result<Found, String> {
    let list = query_action(&web.http, "Search", &[search_args(q)], &q.language).await?;
    let currency = number(&list["results"][0], "eCurrency") as i32;
    let mut found = Found { goods: read_goods(&list), total: number(&list, "total_count"), currency, ..Default::default() };
    if q.start == 0 {
        // The groups of tags and the games stand in the page itself.
        let app = q.app_id.to_string();
        let mut args = vec![("l", q.language.as_str())];
        if q.app_id != 0 {
            args.push(("appid", &app));
        }
        let url = reqwest::Url::parse_with_params("https://steamcommunity.com/market/search", args).map_err(|e| e.to_string())?;
        // A list without its filters is better than none.
        if let Ok(all) = crate::market::page(web, url.as_str()).await.and_then(|body| super::answers(&body)) {
            found.facets = match q.app_id {
                753 => read_facets(&answer(&all, "marketfilters")["facets"]),
                _ => all.iter().find(|(key, _)| key[1] == "app_facets").map(|a| read_facets(&a.1)).unwrap_or_default(),
            };
            found.games = read_games(&all);
        }
    }
    Ok(found)
}

/// Offers of an item. `names` says what sets each apart.
fn read_offers(v: &Value, names: &[(u64, String)]) -> Listing {
    let offers = rows(&v["listings"])
        .iter()
        .map(|l| {
            let d = &l["description"];
            let notes = rows(&l["asset"]["asset_properties"]).iter().filter_map(|p| {
                let label = names.iter().find(|n| n.0 == number(p, "propertyid"))?.1.clone();
                let value = ["float_value", "int_value"].into_iter().find_map(|k| match &p[k] {
                    Value::String(s) => Some(s.clone()),
                    Value::Number(n) => Some(n.to_string()),
                    _ => None,
                })?;
                Some((label, value))
            });
            Offer {
                id: number(l, "listingid"),
                name: [text(d, "market_name"), text(d, "name")].into_iter().find(|n| !n.is_empty()).unwrap_or_default(),
                kind: text(d, "type"),
                color: color(d, "name_color"),
                icon: text(d, "icon_url"),
                price: text(l, "strSubtotal"),
                notes: notes.collect(),
            }
        })
        .filter(|o| o.id != 0 && !o.price.is_empty())
        .collect();
    Listing { offers, total: number(v, "total_count") }
}

pub(super) async fn offers(web: &Web, of: &Stall, start: u32, language: &str) -> Result<Listing, String> {
    let filters: serde_json::Map<String, Value> = of.filters.iter().map(|(group, tag)| (group.clone(), json!([tag]))).collect();
    let args = json!({ "appid": of.app_id, "strItemName": of.name, "filters": filters, "accessoryFilters": {}, "propertyFilters": {}, "start": start });
    let mut v = query_action(&web.http, "QueryListingsForItem", std::slice::from_ref(&args), language).await?;
    if number(&v, "eResult") != 1 {
        // Steam is often busy for a moment only.
        tokio::time::sleep(std::time::Duration::from_millis(1500)).await;
        v = query_action(&web.http, "QueryListingsForItem", &[args], language).await?;
    }
    if number(&v, "eResult") != 1 {
        return Err(crate::market::MARKET_BUSY.into());
    }
    Ok(read_offers(&v, &of.notes))
}

/// The page of an item. `name` may stand for a group of items (every state of
/// a weapon): then the first of them is shown, with the others beside it.
pub(super) fn read_item(body: &str, all: &Answers, app: AppId, name: &str) -> Result<ItemPage, String> {
    let of = |what: &str, item: &str| all.iter().find(|(key, _)| key[0] == "market" && key[1] == what && key[3] == item).map(|a| &a.1);
    let first = |what: &str| all.iter().find(|(key, _)| key[0] == "market" && key[1] == what && key[3].is_string());
    let (item, d) = match of("description", name) {
        Some(d) => (name.to_owned(), d),
        None => first("description").map(|(key, d)| (text_of(&key[3]), d)).ok_or("Steam didn't send this item")?,
    };
    let icon = text(d, "icon_url");
    let about = |what: &str| all.iter().find(|(key, _)| key[0] == "StoreItem" && key[1] == format!("app_{app}") && key[2] == what).map_or(&Value::Null, |a| &a.1);
    let game = text(about("default_info"), "name");
    let notes: Vec<(u64, String)> = rows(&answer(all, "AssetPropertySchema")["property_schemas"]).iter().map(|n| (number(n, "id"), text(n, "localized_label"))).filter(|n| !n.1.is_empty()).collect();
    let listing = read_offers(first_page(answer(all, "market_item_search")), &notes);
    let history = of("pricehistory", &item);
    let book = of("orderbook", &item).map(|b| Book {
        currency: number(b, "eCurrency") as i32,
        sell: ladder(b.get("rgCompactSellOrders")),
        buy: ladder(b.get("rgCompactBuyOrders")),
        sellers: number(b, "cSellOrders"),
        buyers: number(b, "cBuyOrders"),
    });
    let mut variants: Vec<Variant> = embedded(body, "[{\\\"bucket_id\\\"").map(|v| rows(&v).iter().map(read_variant).filter(|v| !v.hash_name.is_empty() && !v.label.is_empty()).collect()).unwrap_or_default();
    // The tabs have every state, also one that nobody sells.
    if variants.iter().any(|v| !v.wear.is_empty()) {
        let facets = all.iter().find(|(key, _)| key[1] == "app_facets").map(|a| read_facets(&a.1)).unwrap_or_default();
        for (wear, label, _) in facets.iter().find(|f| f.name == "Exterior").map_or(&[][..], |f| &f.tags) {
            if wear.starts_with("WearCategory") && wear != "WearCategoryNA" && variants.iter().all(|v| &v.wear != wear) {
                variants.push(Variant { label: label.clone(), wear: wear.clone(), ..Default::default() });
            }
        }
    }
    // The page asked for its offers under this name. When Steam was busy it did not,
    // but the item still names its group.
    let asked = all.iter().find(|(key, _)| key[0] == "market_item_search").map(|a| text(&a.0[1], "strItemName"));
    let name = asked.into_iter().chain([text(d, "market_bucket_group_id")]).find(|n| !n.is_empty()).unwrap_or_else(|| item.clone());
    let stall = Stall { app_id: app, name, filters: variants.iter().find(|v| v.hash_name == item).map(|v| v.filters.clone()).unwrap_or_default(), notes };
    Ok(ItemPage {
        stall,
        title: [text(d, "name"), text(d, "market_name")].into_iter().find(|n| !n.is_empty()).unwrap_or_default(),
        good: Good {
            app_id: app,
            game,
            game_icon: pictures(app, about("include_assets")).1,
            hash_name: item,
            name: [text(d, "market_name"), text(d, "name")].into_iter().find(|n| !n.is_empty()).unwrap_or_default(),
            kind: text(d, "type"),
            color: color(d, "name_color"),
            icon: icon.clone(),
            for_sale: listing.total,
            price: listing.offers.first().map(|o| o.price.clone()).unwrap_or_default(),
        },
        large_icon: Some(text(d, "icon_url_large")).filter(|i| !i.is_empty()).unwrap_or(icon),
        // The state stands in the tabs already.
        lines: rows(&d["descriptions"]).iter().filter(|l| l["name"] != "exterior_wear").map(|l| (without_marks(&text(l, "value")), color(l, "color"))).collect(),
        tags: rows(&d["tags"]).iter().map(|t| (text(t, "localized_category_name"), text(t, "localized_tag_name"))).filter(|t| !t.1.is_empty()).collect(),
        commodity: d["commodity"] == true,
        variants,
        currency: history.map(|h| number(h, "ecurrency")).filter(|c| *c > 0).or(book.as_ref().map(|b| b.currency as u64)).unwrap_or(1) as i32,
        history: history.map(|h| rows(&h["prices"]).iter().filter_map(|p| Some((p["time"].as_u64()?, p["price_median"].as_f64()?, number(p, "purchases") as u32))).collect()).unwrap_or_default(),
        book,
        listing,
    })
}

/// Without the marks around what is in a case (`[container_item index="0"]…[/container_item]`).
fn without_marks(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    while let Some(at) = ["[container_item", "[/container_item"].iter().filter_map(|m| rest.find(m)).min() {
        let Some(end) = rest[at..].find(']') else { break };
        out.push_str(&rest[..at]);
        rest = &rest[at + end + 1..];
    }
    out + rest
}

fn read_variant(v: &Value) -> Variant {
    let filters: Vec<(String, String)> = rows(&v["filters"]).iter().map(|f| (text_of(&f[0]), text_of(&f[1]))).filter(|f| !f.0.is_empty() && !f.1.is_empty()).collect();
    let tag = |group: &str| filters.iter().find(|f| f.0 == group).map(|f| f.1.clone()).unwrap_or_default();
    Variant { hash_name: text(v, "bucket_id"), label: text(v, "localized_name_inside_group"), price: text(v, "strPrice"), quality: tag("Quality"), wear: tag("Exterior"), filters }
}

fn text_of(v: &Value) -> String {
    v.as_str().unwrap_or_default().to_owned()
}

#[cfg(test)]
pub(super) fn args_of(q: &Query) -> Value {
    search_args(q)
}
