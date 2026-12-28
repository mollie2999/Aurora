//! Signed-in steamcommunity.com session and the Community Market.
//!
//! The web session is made the same way the official client makes it: a
//! short-lived access token generated from your saved sign-in, sent as the
//! `steamLoginSecure` cookie. It lives in memory only. Listing an item still
//! needs your confirmation in the Steam Mobile app, exactly like on Steam.

use model::{AppId, SteamId};
use net::Connection;
use proto::*;
use serde_json::Value;

use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::watch;

pub struct Web {
    pub http: reqwest::Client,
    pub me: SteamId,
    pub session_id: String,
    /// The value of the `steamLoginSecure` cookie.
    pub(crate) login: String,
    /// The value of the `steamparental` cookie: Family View has ended.
    pub(crate) parental: String,
}

impl Web {
    /// A signed-out session, for public pages.
    pub fn anonymous() -> Web {
        Web { http: crate::http(), me: 0, session_id: String::new(), login: String::new(), parental: String::new() }
    }
}

#[derive(Default)]
pub struct Cache {
    web: tokio::sync::Mutex<Option<(Arc<Web>, Instant)>>,
    /// What the PIN of Family View has opened: the `sessionid` that Steam was
    /// told, and its answer once it is there.
    opened: Option<(String, watch::Receiver<Option<model::Secret>>)>,
}

impl Cache {
    /// An empty one for a session that Family View doesn't limit any more. It waits
    /// for `token`, unless the other end is dropped.
    pub(crate) fn opened(session_id: String, token: watch::Receiver<Option<model::Secret>>) -> WebCache {
        Arc::new(Cache { opened: Some((session_id, token)), ..Default::default() })
    }

    /// An empty one after a lost connection.
    pub(crate) fn again(&self) -> WebCache {
        Arc::new(Cache { opened: self.opened.clone(), ..Default::default() })
    }
}

pub type WebCache = Arc<Cache>;

const COMMUNITY: &str = "https://steamcommunity.com";
pub(crate) const STEAM_WEB_HOSTS: [&str; 3] = ["steamcommunity.com", "store.steampowered.com", "help.steampowered.com"];
pub(crate) const MARKET_BUSY: &str = "The Market is busy. Try again in a minute.";
/// The same for a question about one price.
pub const PRICES_BUSY: &str = "Steam is limiting price requests. Try again in a minute.";
/// Two reasons that hold for every game of an inventory, as "private" does.
pub const INVENTORY_BUSY: &str = "Steam is limiting inventory requests. Try again in a minute.";
pub const INVENTORY_SIGN_IN: &str = "Couldn't sign in to Steam Community to read this inventory";

/// The address the Market's pages ask for their lists: `q` names the action,
/// `qp` holds its arguments as JSON.
fn action_url(action: &str, args: &[Value]) -> Result<reqwest::Url, String> {
    let qp = serde_json::to_string(args).map_err(|e| e.to_string())?;
    let mut url = reqwest::Url::parse(&format!("{COMMUNITY}/market/actions")).map_err(|e| e.to_string())?;
    url.query_pairs_mut().append_pair("q", action).append_pair("qp", &qp);
    Ok(url)
}

/// What a browser would ask with, for Steam's name of a language.
fn accept_language(name: &str) -> Option<&'static str> {
    Some(match name {
        "french" => "fr",
        "spanish" => "es",
        "russian" => "ru",
        "schinese" => "zh-CN",
        "english" => "en",
        _ => return None,
    })
}

/// Ask the Market something. The answer comes wrapped in `data`.
/// `language`: the one its texts come in, "" for the account's own.
pub(crate) async fn query_action(http: &reqwest::Client, action: &str, args: &[Value], language: &str) -> Result<Value, String> {
    let mut ask = http.get(action_url(action, args)?).header("x-valve-request-type", "queryAction").header("Referer", format!("{COMMUNITY}/market/"));
    if let Some(language) = accept_language(language) {
        ask = ask.header("Accept-Language", language);
    }
    let resp = ask.send().await.map_err(|e| e.to_string())?;
    if resp.status() == reqwest::StatusCode::TOO_MANY_REQUESTS {
        return Err(MARKET_BUSY.into());
    }
    if !resp.status().is_success() {
        return Err(format!("Steam answered {}", resp.status()));
    }
    let v: Value = resp.json().await.map_err(|e| e.to_string())?;
    Ok(v.get("data").cloned().unwrap_or(v))
}

/// The signed-in web session, made on first use and renewed every 20 minutes.
pub async fn web(conn: &Connection, me: SteamId, refresh: &str, cache: &WebCache) -> Result<Arc<Web>, String> {
    let mut slot = cache.web.lock().await;
    let token = match &cache.opened {
        Some((_, token)) => token.clone().wait_for(Option::is_some).await.ok().and_then(|token| token.clone()),
        None => None,
    };
    if let Some((w, at)) = slot.as_ref() {
        if at.elapsed() < Duration::from_secs(20 * 60) {
            return Ok(w.clone());
        }
    }
    let req = CAuthenticationAccessTokenGenerateForAppRequest { refresh_token: Some(refresh.to_string()), steamid: Some(me), ..Default::default() };
    let r: CAuthenticationAccessTokenGenerateForAppResponse =
        conn.call("Authentication.GenerateAccessTokenForApp#1", &req).await.map_err(|e| e.to_string())?;
    if r.access_token().is_empty() {
        return Err("Steam didn't give a web sign-in".into());
    }
    let session_id = cache.opened.as_ref().map_or_else(new_session_id, |(id, _)| id.clone());
    let login = format!("{me}%7C%7C{}", r.access_token());
    let parental = token.map(|token| format!("{}%7C%7C{}", unix_millis(), encode(&token.0))).unwrap_or_default();
    let http = build_web_http(build_cookie_jar(&login, &session_id, &parental))?;
    let w = Arc::new(Web { http, me, session_id, login, parental });
    *slot = Some((w.clone(), Instant::now()));
    Ok(w)
}

fn unix_millis() -> u128 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis())
}

pub(crate) fn build_cookie_jar(login: &str, session_id: &str, parental: &str) -> Arc<reqwest::cookie::Jar> {
    let jar = Arc::new(reqwest::cookie::Jar::default());
    for host in STEAM_WEB_HOSTS.into_iter().chain([crate::chat_attachments::HOST]) {
        let url: reqwest::Url = format!("https://{host}").parse().unwrap();
        // Omit Domain= so cookies stay host-only and cannot be sent to subdomains.
        jar.add_cookie_str(&format!("steamLoginSecure={login}; Path=/; Secure; HttpOnly"), &url);
        jar.add_cookie_str(&format!("sessionid={session_id}; Path=/; Secure"), &url);
        if !parental.is_empty() {
            jar.add_cookie_str(&format!("steamparental={parental}; Path=/; Secure; HttpOnly"), &url);
        }
    }
    jar
}

fn build_web_http(jar: Arc<reqwest::cookie::Jar>) -> Result<reqwest::Client, String> {
    let redirect = reqwest::redirect::Policy::custom(|attempt| {
        if attempt.previous().iter().any(|url| url.host_str() == Some(crate::chat_attachments::HOST)) {
            return attempt.error("Steam Chat redirected the request");
        }
        if attempt.previous().len() >= 10 {
            return attempt.error("too many redirects");
        }
        if check_steam_url_parts(attempt.url(), &STEAM_WEB_HOSTS).is_ok() {
            attempt.follow()
        } else {
            attempt.error("redirect leaves allowed Steam origins")
        }
    });
    reqwest::Client::builder()
        .cookie_provider(jar)
        .redirect(redirect)
        .timeout(Duration::from_secs(20))
        .build()
        .map_err(|e| e.to_string())
}

fn decode_percent_segment(seg: &str) -> Result<String, String> {
    let bytes = seg.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = bytes.get(i + 1..i + 3).and_then(|s| std::str::from_utf8(s).ok()).ok_or_else(|| "invalid percent-encoding in URL path".to_string())?;
            let b = u8::from_str_radix(hex, 16).map_err(|_| "invalid percent-encoding in URL path".to_string())?;
            out.push(b);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    if out.iter().any(|&b| b == b'/' || b == b'\\' || b < 0x20 || b == 0x7f) {
        return Err("forbidden character in URL path".into());
    }
    String::from_utf8(out).map_err(|_| "non-UTF-8 URL path".into())
}

fn check_segment(seg: &str) -> Result<(), String> {
    if seg == "." || seg == ".." {
        return Err("path traversal in URL".into());
    }
    let decoded = decode_percent_segment(seg)?;
    if decoded == "." || decoded == ".." {
        return Err("encoded path traversal in URL".into());
    }
    Ok(())
}

fn check_steam_url_parts(url: &reqwest::Url, allowed_hosts: &[&str]) -> Result<(), String> {
    if url.scheme() != "https" {
        return Err("Steam URL must use https".into());
    }
    let Some(host) = url.host_str() else {
        return Err("Steam URL missing host".into());
    };
    if !allowed_hosts.contains(&host) {
        return Err("not a Steam URL".into());
    }
    if !url.username().is_empty() || url.password().is_some() || url.port().is_some() {
        return Err("unexpected authority components in Steam URL".into());
    }
    if let Some(segments) = url.path_segments() {
        for seg in segments {
            check_segment(seg)?;
        }
    }
    Ok(())
}

pub(crate) fn validate_steam_url_hosts(raw: &str, allowed_hosts: &[&str]) -> Result<reqwest::Url, String> {
    if raw.bytes().any(|b| b < 0x20 || b == 0x7f) || raw.contains('\\') {
        return Err("forbidden character in URL".into());
    }
    let url = reqwest::Url::parse(raw).map_err(|e| e.to_string())?;
    check_steam_url_parts(&url, allowed_hosts)?;
    // Check raw pre-normalization segments so literal `/../` is rejected before Url::parse collapses it.
    if let Some((_, after_scheme)) = raw.split_once("://") {
        let before_q = after_scheme.split(['?', '#']).next().unwrap_or("");
        if let Some((_, raw_path)) = before_q.split_once('/') {
            for seg in raw_path.split('/') {
                check_segment(seg)?;
            }
        }
    }
    Ok(url)
}

pub(crate) fn validate_steam_url(raw: &str, expected_host: &str) -> Result<reqwest::Url, String> {
    validate_steam_url_hosts(raw, &[expected_host])
}

pub(crate) fn new_session_id() -> String {
    auth::random_hex(12)
}

/// A page of someone else's inventory, from the address Steam's own inventory
/// page reads. The connection has a service for it (`Econ`), but SteamInRust
/// reports that it refuses every account except your own, public or not.
/// A public inventory can be read without a session too.
pub async fn others_inventory(web: Option<&Web>, steam_id: SteamId, app_id: AppId, context_id: u64, language: &str, start: Option<u64>) -> Result<CEconGetInventoryItemsWithDescriptionsResponse, String> {
    let mut url = format!("{COMMUNITY}/inventory/{steam_id}/{app_id}/{context_id}?l={language}&count=2000");
    if let Some(asset) = start {
        url.push_str(&format!("&start_assetid={asset}"));
    }
    let http = web.map_or_else(crate::http, |w| w.http.clone());
    let r = http.get(url).timeout(Duration::from_secs(20)).send().await.map_err(|e| e.to_string())?;
    let status = r.status().as_u16();
    inventory_page(status, web.is_some(), &r.text().await.map_err(|e| e.to_string())?)
}

/// The page has the fields of the service's answer, as JSON. Steam refuses it
/// with a 403. Signed out, the inventory may still be one that friends can see.
fn inventory_page(status: u16, signed_in: bool, body: &str) -> Result<CEconGetInventoryItemsWithDescriptionsResponse, String> {
    match status {
        200 => {}
        403 => return Err(if signed_in { "private" } else { INVENTORY_SIGN_IN }.into()),
        429 => return Err(INVENTORY_BUSY.into()),
        _ => return Err(format!("Steam answered {status}")),
    }
    let v: Value = serde_json::from_str(body).map_err(|e| e.to_string())?;
    if !v.get("success").is_some_and(yes) {
        return Err(Some(str_of(&v, "error")).filter(|e| !e.is_empty()).unwrap_or_else(|| "Steam didn't return this inventory".into()));
    }
    let id = |v: &Value, key: &str| v.get(key).and_then(num);
    let text = |v: &Value, key: &str| Some(str_of(v, key));
    let list = |v: &Value, key: &str| v.get(key).and_then(|l| l.as_array()).cloned().unwrap_or_default();
    let lines = |v: &Value, key: &str| list(v, key).iter().map(|l| CEconItemDescriptionLine { value: text(l, "value"), color: text(l, "color"), ..Default::default() }).collect();
    Ok(CEconGetInventoryItemsWithDescriptionsResponse {
        assets: list(&v, "assets")
            .iter()
            .map(|a| CEconAsset {
                contextid: id(a, "contextid"),
                assetid: id(a, "assetid"),
                classid: id(a, "classid"),
                instanceid: id(a, "instanceid"),
                amount: id(a, "amount").map(|n| n as i64),
                ..Default::default()
            })
            .collect(),
        descriptions: list(&v, "descriptions")
            .iter()
            .map(|d| CEconItemDescription {
                classid: id(d, "classid"),
                instanceid: id(d, "instanceid"),
                background_color: text(d, "background_color"),
                icon_url: text(d, "icon_url"),
                icon_url_large: text(d, "icon_url_large"),
                descriptions: lines(d, "descriptions"),
                owner_descriptions: lines(d, "owner_descriptions"),
                tradable: d.get("tradable").map(yes),
                marketable: d.get("marketable").map(yes),
                commodity: d.get("commodity").map(yes),
                actions: list(d, "actions").iter().map(|x| CEconItemAction { link: text(x, "link"), name: text(x, "name") }).collect(),
                name: text(d, "name"),
                name_color: text(d, "name_color"),
                r#type: text(d, "type"),
                market_name: text(d, "market_name"),
                market_hash_name: text(d, "market_hash_name"),
                market_fee: text(d, "market_fee"),
                market_tradable_restriction: id(d, "market_tradable_restriction").map(|n| n as i32),
                market_marketable_restriction: id(d, "market_marketable_restriction").map(|n| n as i32),
                tags: list(d, "tags")
                    .iter()
                    .map(|t| CEconItemTag {
                        category: text(t, "category"),
                        internal_name: text(t, "internal_name"),
                        localized_category_name: text(t, "localized_category_name"),
                        localized_tag_name: text(t, "localized_tag_name"),
                        color: text(t, "color"),
                        ..Default::default()
                    })
                    .collect(),
                ..Default::default()
            })
            .collect(),
        more_items: v.get("more_items").map(yes),
        last_assetid: id(&v, "last_assetid"),
        total_inventory_count: id(&v, "total_inventory_count").map(|n| n as u32),
        ..Default::default()
    })
}

/// Steam writes yes as `1` or as `true`.
fn yes(v: &Value) -> bool {
    v.as_bool().unwrap_or(num(v) == Some(1))
}

/// Every game with items in an account's inventory, read from the
/// `g_rgAppContextData` list that Steam's inventory page is built from.
pub async fn inventory_apps(web: Option<&Web>, steam_id: SteamId) -> (Result<Vec<model::InventoryApp>, String>, Option<model::fees::Rules>) {
    let url = format!("{COMMUNITY}/profiles/{steam_id}/inventory/");
    let resp = match web {
        Some(w) => w.http.get(&url).send().await,
        None => crate::http().get(&url).send().await,
    };
    let body = match resp {
        Ok(r) => r.text().await.map_err(|e| e.to_string()),
        Err(e) => Err(e.to_string()),
    };
    match body {
        // Signed out, one that friends can see looks private too.
        Ok(b) => (parse_app_contexts(&b).map_err(|e| if web.is_none() && e == "private" { INVENTORY_SIGN_IN.into() } else { e }), wallet_rules(&b)),
        Err(e) => (Err(e), None),
    }
}

/// Fee rules for the signed-in wallet, from a page's `g_rgWalletInfo`.
pub fn wallet_rules(body: &str) -> Option<model::fees::Rules> {
    let at = body.find("g_rgWalletInfo")?;
    let rest = &body[at..];
    let start = rest.find('{')?;
    let v: Value = serde_json::Deserializer::from_str(&rest[start..]).into_iter::<Value>().next()?.ok()?;
    let f = |k: &str| v.get(k).and_then(|x| x.as_f64().or_else(|| x.as_str()?.parse().ok()));
    let d = model::fees::Rules::default();
    Some(model::fees::Rules {
        minimum: f("wallet_fee_minimum").map(|x| x as u64).unwrap_or(d.minimum).max(1),
        percent: f("wallet_fee_percent").unwrap_or(d.percent),
        base: f("wallet_fee_base").map(|x| x as u64).unwrap_or(d.base),
        game_default: f("wallet_publisher_fee_percent_default").unwrap_or(d.game_default),
    })
}

pub fn parse_app_contexts(body: &str) -> Result<Vec<model::InventoryApp>, String> {
    let Some(at) = body.find("g_rgAppContextData") else {
        return Err(if body.contains("profile_private_info") || body.contains("private_profile") { "private".into() } else { "unavailable".into() });
    };
    let rest = &body[at..];
    let start = rest.find('{').ok_or("unavailable")?;
    let value = serde_json::Deserializer::from_str(&rest[start..]).into_iter::<Value>().next().ok_or("unavailable")?.map_err(|e| e.to_string())?;
    let mut apps: Vec<model::InventoryApp> = value
        .as_object()
        .map(|o| o.values().collect::<Vec<_>>())
        .unwrap_or_default()
        .into_iter()
        .filter_map(|a| {
            let app_id = num(a.get("appid")?)? as AppId;
            let mut contexts: Vec<(u64, String, u32)> = a
                .get("rgContexts")
                .and_then(|c| c.as_object())
                .map(|c| {
                    c.values()
                        .filter_map(|x| {
                            let id = num(x.get("id")?)?;
                            Some((id, str_of(x, "name"), x.get("asset_count").and_then(num).unwrap_or(0) as u32))
                        })
                        .collect()
                })
                .unwrap_or_default();
            contexts.sort_by_key(|c| c.0);
            Some(model::InventoryApp { app_id, name: str_of(a, "name"), icon: Some(str_of(a, "icon")).filter(|s| !s.is_empty()), contexts })
        })
        .collect();
    let count = |a: &model::InventoryApp| a.contexts.iter().map(|c| c.2 as u64).sum::<u64>();
    apps.sort_by(|a, b| count(b).cmp(&count(a)).then_with(|| a.name.cmp(&b.name)));
    Ok(apps)
}

fn num(v: &Value) -> Option<u64> {
    v.as_u64().or_else(|| v.as_str()?.replace(',', "").parse().ok())
}

fn str_of(v: &Value, key: &str) -> String {
    v.get(key).and_then(|n| n.as_str()).unwrap_or_default().to_string()
}

pub(crate) fn encode(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

/// Market listing page of an item.
pub fn listing_url(app: AppId, hash_name: &str) -> String {
    format!("{COMMUNITY}/market/listings/{app}/{}", encode(hash_name))
}

/// What an item's market page tells us: order book, price history, fee rules.
#[derive(Default)]
struct Page {
    name_id: Option<u64>,
    rules: Option<model::fees::Rules>,
    book: Option<Value>,
    history: Option<Value>,
}

async fn listing_page(http: &reqwest::Client, app: AppId, hash_name: &str) -> Page {
    let Ok(r) = http.get(listing_url(app, hash_name)).send().await else { return Page::default() };
    if !r.status().is_success() {
        return Page::default();
    }
    let body = r.text().await.unwrap_or_default();
    Page {
        // Older market pages load the order book with a separate request.
        name_id: body.find("Market_LoadOrderSpread(").and_then(|at| {
            let rest = &body[at + "Market_LoadOrderSpread(".len()..];
            rest.trim_start().chars().take_while(|c| c.is_ascii_digit()).collect::<String>().parse().ok()
        }),
        rules: wallet_rules(&body),
        // Current market pages embed their data as an escaped JSON string.
        book: embedded(&body, r#"{\"amtMaxBuyOrder\""#),
        history: embedded(&body, r#"{\"ecurrency\":"#).filter(|v| v.get("prices").is_some()),
    }
}

/// Parse the JSON object starting at `marker` inside a JS string literal.
pub(crate) fn embedded(body: &str, marker: &str) -> Option<Value> {
    let at = body.find(marker)?;
    let mut text = String::new();
    let mut chars = body[at..].chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next()? {
                'n' => text.push('\n'),
                't' => text.push('\t'),
                'u' => {
                    let hex: String = chars.by_ref().take(4).collect();
                    text.push(char::from_u32(u32::from_str_radix(&hex, 16).ok()?).unwrap_or('?'));
                }
                other => text.push(other),
            }
        } else if c == '"' {
            break; // end of the JS string
        } else {
            text.push(c);
        }
    }
    serde_json::Deserializer::from_str(&text).into_iter::<Value>().next()?.ok()
}

/// [price, count, price, count, ...] -> pairs, best first as Steam sends them.
pub(crate) fn ladder(v: Option<&Value>) -> Vec<(u64, u64)> {
    let nums: Vec<u64> = v.and_then(|x| x.as_array()).map(|a| a.iter().filter_map(num).collect()).unwrap_or_default();
    nums.chunks(2).filter(|c| c.len() == 2).map(|c| (c[0], c[1])).collect()
}

pub async fn price(web: Option<&Web>, app: AppId, hash_name: &str, currency: i32, country: &str, full: bool) -> Result<model::MarketPrice, String> {
    let fallback = crate::http();
    let http = web.map(|w| &w.http).unwrap_or(&fallback);
    let currency = if currency > 0 { currency } else { 1 };
    let mut out = model::MarketPrice { currency, ..Default::default() };
    let r = http
        .get(format!("{COMMUNITY}/market/priceoverview/"))
        .query(&[("appid", app.to_string()), ("currency", currency.to_string()), ("market_hash_name", hash_name.to_string())])
        .send()
        .await
        .map_err(|e| e.to_string())?;
    if r.status().as_u16() == 429 {
        return Err(PRICES_BUSY.into());
    }
    let v: Value = r.json().await.unwrap_or(Value::Null);
    if v.get("success").and_then(|s| s.as_bool()) == Some(true) {
        out.lowest = v.get("lowest_price").and_then(|s| s.as_str()).map(String::from);
        out.median = v.get("median_price").and_then(|s| s.as_str()).map(String::from);
        out.volume = v.get("volume").and_then(num);
    }
    if !full {
        return Ok(out);
    }
    let page = listing_page(http, app, hash_name).await;
    out.fee_rules = page.rules;
    if let Some(book) = &page.book {
        let book_currency = book.get("eCurrency").and_then(num).map(|c| c as i32);
        // Only use the embedded book if it's in your wallet currency.
        if book_currency.is_none_or(|c| c == currency) {
            out.highest_buy = book.get("amtMaxBuyOrder").and_then(num);
            out.lowest_sell = book.get("amtMinSellOrder").and_then(num);
            out.buy_count = book.get("cBuyOrders").and_then(num);
            out.sell_count = book.get("cSellOrders").and_then(num);
            out.buy_ladder = ladder(book.get("rgCompactBuyOrders")).into_iter().take(8).collect();
            out.sell_ladder = ladder(book.get("rgCompactSellOrders")).into_iter().take(8).collect();
        }
    }
    if let Some(h) = &page.history {
        let same = h.get("ecurrency").and_then(num).map(|c| c as i32).is_none_or(|c| c == currency);
        if same {
            out.history = h
                .get("prices")
                .and_then(|p| p.as_array())
                .map(|p| {
                    p.iter()
                        .filter_map(|x| Some((num(x.get("time")?)?, x.get("price_median")?.as_f64()?, x.get("purchases").and_then(num).unwrap_or(0) as u32)))
                        .collect()
                })
                .unwrap_or_default();
        }
    }
    if out.lowest_sell.is_none() {
        if let Some(id) = page.name_id {
            let h: Value = http
                .get(format!("{COMMUNITY}/market/itemordershistogram"))
                .query(&[
                    ("country", country.to_uppercase()),
                    ("language", "english".into()),
                    ("currency", currency.to_string()),
                    ("item_nameid", id.to_string()),
                    ("two_factor", "0".into()),
                ])
                .send()
                .await
                .map_err(|e| e.to_string())?
                .json()
                .await
                .unwrap_or(Value::Null);
            out.highest_buy = h.get("highest_buy_order").and_then(num);
            out.lowest_sell = h.get("lowest_sell_order").and_then(num);
            out.buy_count = h.get("buy_order_count").and_then(num);
            out.sell_count = h.get("sell_order_count").and_then(num);
        }
    }
    if out.lowest.is_none() && out.lowest_sell.is_none() && out.volume.is_none() {
        return Err("Nobody is selling this item right now".into());
    }
    Ok(out)
}

/// Between two pages of the search. How fast Steam lets one ask is not known.
const SEARCH_PAUSE: Duration = Duration::from_millis(1300);

/// The prices of many items at once, as browser extensions read them: the search
/// of the Market lists a hundred items at a time, each with its cheapest offer.
/// `found` gets the prices of `names` as they come. What the search does not
/// list has to be asked for by [`price`].
pub async fn price_pages(web: Option<&Web>, app: AppId, names: &[String], currency: i32, found: impl FnMut(String, model::MarketPrice)) -> Result<(), String> {
    let http = &web.map_or_else(crate::http, |w| w.http.clone());
    let page = |args: Value| async move { query_action(http, "Search", &[args], "").await };
    search_prices(page, SEARCH_PAUSE, app, names, currency, found).await
}

async fn search_prices<F: Future<Output = Result<Value, String>>>(page: impl Fn(Value) -> F, pause: Duration, app: AppId, names: &[String], currency: i32, mut found: impl FnMut(String, model::MarketPrice)) -> Result<(), String> {
    use std::collections::{BTreeSet, HashSet};
    let mut left: HashSet<&str> = names.iter().map(String::as_str).collect();
    // What to look for, and how many pages at most. The cards, backgrounds and
    // emoticons of Steam are found by their game, which begins their name. For
    // other games the search has what sells best first.
    let queries: Vec<(Value, u32)> = if app == 753 {
        let games: BTreeSet<&str> = names.iter().filter_map(|n| n.split_once('-')).map(|n| n.0).filter(|g| !g.is_empty() && g.bytes().all(|b| b.is_ascii_digit())).collect();
        games.into_iter().map(|g| (serde_json::json!({ "Game": [format!("app_{g}")] }), 4)).collect()
    } else {
        vec![(serde_json::json!({}), 10)]
    };
    let currency = if currency > 0 { currency } else { 1 };
    let mut first = true;
    for (filters, pages) in queries {
        let mut start = 0;
        for _ in 0..pages {
            if left.is_empty() {
                return Ok(());
            }
            if !std::mem::take(&mut first) {
                tokio::time::sleep(pause).await;
            }
            let answer = page(serde_json::json!({ "appid": app, "count": 100, "start": start, "filters": filters, "accessoryFilters": {}, "price": { "eCurrency": currency } })).await?;
            let rows = answer["results"].as_array().map_or(&[][..], |r| r);
            for (name, price) in rows.iter().filter_map(|r| search_price(r, currency)) {
                if left.remove(name.as_str()) {
                    found(name, price);
                }
            }
            start += rows.len() as u64;
            if rows.is_empty() || start >= num(&answer["total_count"]).unwrap_or(0) {
                break;
            }
        }
    }
    Ok(())
}

/// A row of the search as the name of an item and its price. Without the
/// account's sign-in Steam answers in dollars, whatever was asked for: such a
/// row is left out.
fn search_price(row: &Value, currency: i32) -> Option<(String, model::MarketPrice)> {
    let (name, text) = (str_of(row, "strHash"), str_of(row, "strMinSellSubtotal"));
    let offers = num(&row["cSellOrders"]).filter(|n| *n > 0)?;
    if num(&row["eCurrency"]) != Some(currency as u64) || name.is_empty() || text.is_empty() {
        return None;
    }
    Some((name, model::MarketPrice { lowest_sell: model::parse_money(&text), lowest: Some(text), sell_count: Some(offers), currency, ..Default::default() }))
}

/// List an item. Returns whether Steam wants a mobile/email confirmation.
/// Send a trade offer: `give` from your inventory, `take` from theirs.
/// `token` is the partner's trade URL token (needed when you aren't friends).
pub async fn send_trade_offer(web: &Web, partner: SteamId, token: Option<&str>, message: &str, give: &[model::TradeAsset], take: &[model::TradeAsset]) -> Result<model::TradeOfferSent, String> {
    let account = partner & 0xFFFF_FFFF;
    let assets = |list: &[model::TradeAsset]| -> Vec<Value> {
        list.iter()
            .map(|a| serde_json::json!({ "appid": a.app_id, "contextid": a.context_id.to_string(), "amount": a.amount.max(1), "assetid": a.asset_id.to_string() }))
            .collect()
    };
    let offer = serde_json::json!({
        "newversion": true,
        "version": give.len() + take.len() + 1,
        "me": { "assets": assets(give), "currency": [], "ready": false },
        "them": { "assets": assets(take), "currency": [], "ready": false },
    });
    let params = match token {
        Some(t) => serde_json::json!({ "trade_offer_access_token": t }),
        None => serde_json::json!({}),
    };
    let referer = match token {
        Some(t) => format!("{COMMUNITY}/tradeoffer/new/?partner={account}&token={}", encode(t)),
        None => format!("{COMMUNITY}/tradeoffer/new/?partner={account}"),
    };
    let resp = web
        .http
        .post(format!("{COMMUNITY}/tradeoffer/new/send"))
        .header("Referer", referer)
        .form(&[
            ("sessionid", web.session_id.clone()),
            ("serverid", "1".to_string()),
            ("partner", partner.to_string()),
            ("tradeoffermessage", message.to_string()),
            ("json_tradeoffer", offer.to_string()),
            ("captcha", String::new()),
            ("trade_offer_create_params", params.to_string()),
        ])
        .send()
        .await
        .map_err(|e| e.to_string())?;
    let v: Value = resp.json().await.map_err(|e| e.to_string())?;
    trade_result(&v)
}

/// Steam's answer to a trade offer: its id, or `strError`.
fn trade_result(v: &Value) -> Result<model::TradeOfferSent, String> {
    match v.get("tradeofferid").and_then(num) {
        Some(id) if id > 0 => Ok(model::TradeOfferSent {
            id,
            needs_confirmation: v.get("needs_mobile_confirmation").and_then(|b| b.as_bool()).unwrap_or(false) || v.get("needs_email_confirmation").and_then(|b| b.as_bool()).unwrap_or(false),
        }),
        _ => Err(Some(str_of(v, "strError")).filter(|m| !m.is_empty()).unwrap_or_else(|| "Steam didn't accept the trade offer".into())),
    }
}

pub async fn sell(web: &Web, app: AppId, context: u64, asset: u64, amount: u64, receive: u64) -> Result<bool, String> {
    let v: Value = web
        .http
        .post(format!("{COMMUNITY}/market/sellitem/"))
        .header("Referer", format!("{COMMUNITY}/profiles/{}/inventory/", web.me))
        .form(&[
            ("sessionid", web.session_id.clone()),
            ("appid", app.to_string()),
            ("contextid", context.to_string()),
            ("assetid", asset.to_string()),
            ("amount", amount.max(1).to_string()),
            ("price", receive.to_string()),
        ])
        .send()
        .await
        .map_err(|e| e.to_string())?
        .json()
        .await
        .map_err(|e| e.to_string())?;
    if v.get("success").and_then(|s| s.as_bool()) == Some(true) {
        Ok(v.get("requires_confirmation").and_then(num).unwrap_or(0) == 1 || v.get("needs_mobile_confirmation").and_then(|b| b.as_bool()).unwrap_or(false))
    } else {
        Err(Some(str_of(&v, "message")).filter(|m| !m.is_empty()).unwrap_or_else(|| "Steam didn't accept the listing".into()))
    }
}

pub async fn cancel_listing(web: &Web, listing: u64) -> Result<(), String> {
    let r = web
        .http
        .post(format!("{COMMUNITY}/market/removelisting/{listing}"))
        .header("Referer", format!("{COMMUNITY}/market/"))
        .form(&[("sessionid", web.session_id.clone())])
        .send()
        .await
        .map_err(|e| e.to_string())?;
    if r.status().is_success() { Ok(()) } else { Err(format!("Steam answered {}", r.status())) }
}

pub async fn cancel_buy_order(web: &Web, order: u64) -> Result<(), String> {
    let v: Value = web
        .http
        .post(format!("{COMMUNITY}/market/cancelbuyorder/"))
        .header("Referer", format!("{COMMUNITY}/market/"))
        .form(&[("sessionid", web.session_id.clone()), ("buy_orderid", order.to_string())])
        .send()
        .await
        .map_err(|e| e.to_string())?
        .json()
        .await
        .map_err(|e| e.to_string())?;
    if num(v.get("success").unwrap_or(&Value::Null)) == Some(1) { Ok(()) } else { Err("Steam didn't cancel the order".into()) }
}

/// Your active listings, ones on hold or waiting for confirmation, and buy orders.
pub async fn my_listings(web: &Web) -> Result<model::MyListings, String> {
    let all = |action: &'static str, which: Value| {
        all_rows(move |start| {
            let args = [start.into(), 100.into(), which.clone()];
            async move {
                query_action(&web.http, action, &args, "").await.map_err(|e| {
                    tracing::warn!("market {action}: {e}");
                    if e == MARKET_BUSY { e } else { "Couldn't read your listings. Is the market available on your account?".into() }
                })
            }
        })
    };
    let mut out = model::MyListings::default();
    for (category, status) in [
        ("active", model::ListingStatus::Active),
        ("pendingconfirmation", model::ListingStatus::NeedsConfirmation),
        ("onhold", model::ListingStatus::OnHold),
    ] {
        let rows = all("QueryMyListings", serde_json::json!({ "category": category, "bGetAllData": true })).await?;
        out.listings.extend(read_rows(&rows, |x| listing(x, status)));
    }
    // `true` asks for the orders, `false` only for their number.
    out.buy_orders = read_rows(&all("QueryMyBuyOrders", true.into()).await?, buy_order);
    Ok(out)
}

/// Every row of a list of the Market. `page` answers with the rows from an index on.
async fn all_rows<F: Future<Output = Result<Value, String>>>(page: impl Fn(usize) -> F) -> Result<Vec<Value>, String> {
    let mut rows = Vec::new();
    loop {
        let answer = page(rows.len()).await?;
        let part = answer.get("rgItems").and_then(|l| l.as_array()).filter(|_| answer.get("eResult").and_then(num) == Some(1));
        let part = part.ok_or("Steam didn't return your listings")?;
        rows.extend(part.iter().cloned());
        // Steam may send fewer rows than asked for, so only its total says where the list ends.
        let total = answer.get("cTotal").and_then(num).unwrap_or(0) as usize;
        if part.is_empty() || rows.len() >= total || rows.len() >= 2000 {
            return Ok(rows);
        }
    }
}

/// The rows of a list. One without an id is left out: it could not be cancelled either.
fn read_rows<T>(rows: &[Value], read: impl Fn(&Value) -> Option<T>) -> Vec<T> {
    let read: Vec<T> = rows.iter().filter_map(read).collect();
    if read.len() < rows.len() {
        tracing::warn!("market: {} of {} rows can't be read", rows.len() - read.len(), rows.len());
    }
    read
}

/// The first of `keys` that has a text.
fn first_text(v: &Value, keys: &[&str]) -> String {
    keys.iter().map(|key| str_of(v, key)).find(|text| !text.is_empty()).unwrap_or_default()
}

const ITEM_NAMES: [&str; 3] = ["name", "market_name", "market_hash_name"];

/// A row of `QueryMyListings`: the prices in `listing`, the item in
/// `description`, which may be missing.
fn listing(x: &Value, status: model::ListingStatus) -> Option<model::MyListing> {
    let (l, d) = (x.get("listing")?, x.get("description").unwrap_or(&Value::Null));
    if tracing::enabled!(tracing::Level::DEBUG) {
        let keys = ["price", "original_price", "original_price_per_unit", "steam_fee", "steam_fee_per_unit", "publisher_fee", "publisher_fee_per_unit", "currencyid", "status"];
        tracing::debug!("listing fields: {:?}", keys.iter().map(|k| (*k, l.get(*k))).collect::<Vec<_>>());
    }
    // Prices are shown for one piece; the others are for the whole stack.
    let price = |key: &str| l.get(key).and_then(num);
    let amount = l.get("asset").and_then(|a| a.get("amount")).and_then(num).unwrap_or(1).max(1);
    let each = |one: &str, stack: &str| price(one).or_else(|| Some(price(stack)? / amount)).unwrap_or(0);
    let receive = each("original_price_per_unit", "price");
    // Status 17 waits for a confirmation by phone or email.
    let status = if l.get("status").and_then(num) == Some(17) { model::ListingStatus::NeedsConfirmation } else { status };
    Some(model::MyListing {
        listing_id: num(l.get("listingid")?)?,
        app_id: d.get("appid").and_then(num).unwrap_or(0) as AppId,
        name: first_text(d, &ITEM_NAMES),
        game: str_of(d, "type"),
        icon: str_of(d, "icon_url"),
        name_color: Some(str_of(d, "name_color")).filter(|c| !c.is_empty()),
        you_receive: receive,
        buyer_pays: receive + each("steam_fee_per_unit", "steam_fee") + each("publisher_fee_per_unit", "publisher_fee"),
        currency: l.get("currencyid").and_then(num).map(|c| (c as i32) - 2000).filter(|c| *c > 0).unwrap_or(1),
        amount,
        created: l.get("time_created").and_then(num).unwrap_or(0),
        status,
        market_hash_name: str_of(d, "market_hash_name"),
    })
}

/// A row of `QueryMyBuyOrders`: the price in `order`, the item in
/// `description`, which may be missing.
fn buy_order(x: &Value) -> Option<model::BuyOrder> {
    let (o, d) = (x.get("order")?, x.get("description").unwrap_or(&Value::Null));
    let name = first_text(d, &ITEM_NAMES);
    Some(model::BuyOrder {
        order_id: num(o.get("buy_orderid")?)?,
        app_id: d.get("appid").and_then(num).unwrap_or(0) as AppId,
        name: if name.is_empty() { first_text(o, &["market_hash_name", "hash_name"]) } else { name },
        icon: str_of(d, "icon_url"),
        price: o.get("price").and_then(num).unwrap_or(0),
        currency: o.get("wallet_currency").and_then(num).unwrap_or(1) as i32,
        quantity: o.get("quantity").and_then(num).unwrap_or(0),
        remaining: o.get("quantity_remaining").and_then(num).unwrap_or(0),
        market_hash_name: str_of(d, "market_hash_name"),
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    #[test]
    fn reads_listings_and_buy_orders() {
        let mut row = json!({
            "listing": {"listingid": "123", "price": "100", "steam_fee": "5", "publisher_fee": "10", "currencyid": "2003", "time_created": 1_700_000_000, "status": 1},
            "description": {"appid": 730, "name": "Case", "type": "Container", "icon_url": "abc", "name_color": "D2D2D2", "market_hash_name": "Case"},
        });
        let l = super::listing(&row, model::ListingStatus::Active).unwrap();
        assert_eq!((l.listing_id, l.app_id, l.you_receive, l.buyer_pays, l.currency, l.amount), (123, 730, 100, 115, 3, 1));
        assert_eq!((l.name.as_str(), l.market_hash_name.as_str(), l.status), ("Case", "Case", model::ListingStatus::Active));
        // A stack of four has its prices for each piece too.
        for (key, value) in [("asset", json!({"amount": "4"})), ("original_price_per_unit", json!("25")), ("steam_fee_per_unit", json!("1")), ("publisher_fee_per_unit", json!("2")), ("status", json!(17))] {
            row["listing"][key] = value;
        }
        let l = super::listing(&row, model::ListingStatus::Active).unwrap();
        assert_eq!((l.you_receive, l.buyer_pays, l.amount, l.status), (25, 28, 4, model::ListingStatus::NeedsConfirmation));

        let order = json!({
            "order": {"buy_orderid": 77, "price": "250", "wallet_currency": 1, "quantity": "5", "quantity_remaining": "3"},
            "description": {"appid": 570, "name": "Item", "icon_url": "def", "market_hash_name": "Item"},
        });
        let o = super::buy_order(&order).unwrap();
        assert_eq!((o.order_id, o.app_id, o.price, o.quantity, o.remaining), (77, 570, 250, 5, 3));
        assert_eq!((o.name.as_str(), o.market_hash_name.as_str(), o.icon.as_str()), ("Item", "Item", "def"));
        assert!(super::listing(&json!({}), model::ListingStatus::Active).is_none() && super::buy_order(&json!({})).is_none());
    }

    #[test]
    fn a_row_of_the_market_is_shown_with_what_it_has() {
        let listing = |listing, description| {
            let l = super::listing(&json!({"listing": listing, "description": description}), model::ListingStatus::Active).unwrap();
            (l.name, l.you_receive, l.buyer_pays, l.amount)
        };
        let case = || json!({"appid": 730, "name": "", "market_name": "Case", "market_hash_name": "Case (New)"});
        let unknown = json!({"listingid": "1", "price": "100", "steam_fee": "5", "publisher_fee": "10", "original_price_per_unit": null, "steam_fee_per_unit": null, "publisher_fee_per_unit": null});
        assert_eq!(listing(unknown.clone(), case()), ("Case".into(), 100, 115, 1));
        assert_eq!(listing(unknown.clone(), json!(null)), (String::new(), 100, 115, 1));
        assert!(super::listing(&json!({"listing": unknown}), model::ListingStatus::Active).is_some());
        // The prices of a stack, when those for one piece are missing.
        assert_eq!(listing(json!({"listingid": "1", "price": "400", "steam_fee": "20", "publisher_fee": "40", "asset": {"amount": "4"}}), case()), ("Case".into(), 100, 115, 4));

        let rows = [json!({"order": {"buy_orderid": "77", "price": "250", "hash_name": "Item"}}), json!({"order": {"price": "250"}})];
        let orders = super::read_rows(&rows, super::buy_order);
        assert_eq!(orders.iter().map(|o| (o.order_id, o.name.as_str(), o.price)).collect::<Vec<_>>(), [(77, "Item", 250)]);
    }

    #[tokio::test]
    async fn reads_a_list_of_the_market_to_its_end() {
        let list = |total: usize| super::all_rows(move |start| async move { Ok(json!({"eResult": 1, "cTotal": total, "rgItems": (start..total.min(start + 50)).collect::<Vec<_>>()})) });
        assert_eq!(list(0).await, Ok(vec![]));
        assert_eq!(list(120).await.unwrap(), (0..120).map(|n| json!(n)).collect::<Vec<_>>());
        // A total that is never reached doesn't ask for ever.
        assert_eq!(super::all_rows(|start| async move { Ok(json!({"eResult": 1, "cTotal": 9, "rgItems": if start == 0 { vec![1] } else { vec![] }})) }).await, Ok(vec![json!(1)]));
        // What a signed-out session gets.
        let refused = super::all_rows(|_| async { Ok(json!({"eResult": 21, "cTotal": 0, "rgItems": []})) }).await;
        assert_eq!(refused, Err("Steam didn't return your listings".into()));
    }

    #[test]
    fn reads_a_page_of_someone_elses_inventory() {
        let page = json!({
            "assets": [{"appid": 730, "contextid": "2", "assetid": "111", "classid": "9", "instanceid": "3", "amount": "1"}],
            "descriptions": [{"appid": 730, "classid": "9", "instanceid": "3", "name": "Blue pen", "type": "Pen", "icon_url": "abc", "tradable": 1, "marketable": 0,
                "market_hash_name": "Blue pen (New)", "market_tradable_restriction": 7, "name_color": "D2D2D2",
                "descriptions": [{"type": "html", "value": "Writes blue", "color": "9da1a9"}],
                "actions": [{"link": "steam://S%owner_steamid%A%assetid%", "name": "Look at it"}],
                "tags": [{"category": "Rarity", "internal_name": "rare", "localized_category_name": "Rarity", "localized_tag_name": "Rare", "color": "4b69ff"}]}],
            "total_inventory_count": 5, "more_items": 1, "last_assetid": "111", "success": 1, "rwgrsn": -2,
        });
        let r = super::inventory_page(200, true, &page.to_string()).unwrap();
        assert_eq!((r.more_items(), r.last_assetid(), r.total_inventory_count()), (true, 111, 5));
        let (a, d) = (&r.assets[0], &r.descriptions[0]);
        assert_eq!((a.assetid(), a.contextid(), a.amount(), (a.classid(), a.instanceid())), (111, 2, 1, (d.classid(), d.instanceid())));
        assert_eq!((d.name(), d.market_hash_name(), d.tradable(), d.marketable(), d.market_tradable_restriction()), ("Blue pen", "Blue pen (New)", true, false, 7));
        assert_eq!((d.descriptions[0].value(), d.actions[0].name(), d.tags[0].localized_tag_name()), ("Writes blue", "Look at it", "Rare"));
        // An inventory without items has no lists.
        let empty = super::inventory_page(200, false, r#"{"total_inventory_count":0,"success":1,"rwgrsn":-2}"#).unwrap();
        assert!(empty.assets.is_empty() && !empty.more_items());
    }

    #[test]
    fn only_a_refusal_means_that_an_inventory_is_private() {
        let why = |status, body: &str| super::inventory_page(status, true, body).unwrap_err();
        assert_eq!(why(403, "null"), "private");
        assert_eq!(super::inventory_page(403, false, "null").unwrap_err(), super::INVENTORY_SIGN_IN);
        assert_eq!(why(429, "null"), super::INVENTORY_BUSY);
        assert_eq!(why(500, "null"), "Steam answered 500");
        assert_eq!(why(200, "null"), "Steam didn't return this inventory");
        assert_eq!(why(200, r#"{"success":false,"error":"No such app"}"#), "No such app");
    }

    #[tokio::test]
    async fn many_prices_come_from_the_pages_of_the_search() {
        use std::cell::RefCell;
        let row = |name: &str, price: &str, currency: i32| serde_json::json!({ "strHash": name, "cSellOrders": 406795, "eCurrency": currency, "strMinSellSubtotal": price });
        let names = ["Revolution Case", "Fever Case", "Sticker"].map(String::from);
        let asked = RefCell::new(Vec::new());
        let mut prices = Vec::new();
        // Two pages of two rows. Of the items that were not asked for nothing is said.
        let pages = [[row("Revolution Case", "0,16€", 3), row("Glove Case", "1,00€", 3)], [row("Fever Case", "1.234,76€", 3), row("Sticker", "$0.30", 1)]];
        let page = |args: serde_json::Value| {
            asked.borrow_mut().push((args["start"].as_u64().unwrap(), args["filters"].clone(), args["price"]["eCurrency"].as_i64().unwrap()));
            let answer = serde_json::json!({ "total_count": 4, "results": pages[asked.borrow().len() - 1] });
            async move { Ok(answer) }
        };
        super::search_prices(page, std::time::Duration::ZERO, 730, &names, 3, |name, p| prices.push((name, p.lowest_sell, p.lowest, p.sell_count))).await.unwrap();
        assert_eq!(*asked.borrow(), [(0, serde_json::json!({}), 3), (2, serde_json::json!({}), 3)]);
        // Dollars are not passed off as euros.
        assert_eq!(prices, [("Revolution Case".to_owned(), Some(16), Some("0,16€".to_owned()), Some(406795)), ("Fever Case".to_owned(), Some(123476), Some("1.234,76€".to_owned()), Some(406795))]);

        // Items of Steam by their game. It ends once there is nothing left to find.
        let names = ["620-GLaDOS", "620-Chell", "440-Scout", "Mystery"].map(String::from);
        let asked = RefCell::new(Vec::new());
        let page = |args: serde_json::Value| {
            let game = args["filters"]["Game"][0].as_str().unwrap().to_owned();
            let rows: Vec<_> = if game == "app_620" { vec![row("620-GLaDOS", "$0.07", 1), row("620-Chell", "$0.06", 1)] } else { vec![row("440-Scout", "$0.05", 1)] };
            asked.borrow_mut().push(game);
            async move { Ok(serde_json::json!({ "total_count": rows.len(), "results": rows })) }
        };
        let mut count = 0;
        super::search_prices(page, std::time::Duration::ZERO, 753, &names, 0, |_, _| count += 1).await.unwrap();
        assert_eq!((asked.borrow().join(" "), count), ("app_440 app_620".to_owned(), 3));
        super::search_prices(page, std::time::Duration::ZERO, 753, &names[2..3], 1, |_, _| count += 1).await.unwrap();
        assert_eq!((asked.borrow().join(" "), count), ("app_440 app_620 app_440".to_owned(), 4));
        // Steam refuses: what was found stays, the rest is asked for one by one.
        let refused = super::search_prices(|_| async { Err(super::MARKET_BUSY.to_owned()) }, std::time::Duration::ZERO, 730, &names, 1, |_, _| count += 1).await;
        assert_eq!((refused, count), (Err(super::MARKET_BUSY.to_owned()), 4));
    }

    #[tokio::test]
    #[ignore = "asks Steam's public Market"]
    async fn live_prices_of_cards_and_cases() {
        for (app, names) in [(753, ["620-Chell", "440-HEAVY (Trading Card)"]), (730, ["Fever Case", "Kilowatt Case"])] {
            let mut prices = Vec::new();
            super::price_pages(None, app, &names.map(String::from), 1, |name, p| prices.push((name, p.lowest_sell, p.lowest))).await.unwrap();
            println!("{prices:?}");
            assert!(prices.len() == 2 && prices.iter().all(|p| p.1 > Some(0)), "{prices:?}");
        }
    }

    #[test]
    fn builds_the_address_of_an_action() {
        let url = super::action_url("QueryMyBuyOrders", &[0.into(), 100.into(), true.into()]).unwrap();
        assert_eq!(url.as_str(), "https://steamcommunity.com/market/actions?q=QueryMyBuyOrders&qp=%5B0%2C100%2Ctrue%5D");
    }

    #[test]
    fn reads_trade_offer_results() {
        let ok = super::trade_result(&serde_json::json!({"tradeofferid": "123456", "needs_mobile_confirmation": true})).unwrap();
        assert_eq!((ok.id, ok.needs_confirmation), (123456, true));
        assert_eq!(super::trade_result(&serde_json::json!({"strError": "You cannot trade with this user (15)"})), Err("You cannot trade with this user (15)".to_string()));
    }

    #[test]
    fn reads_embedded_order_book() {
        let page = r#"<script>x = JSON.parse("{\"queries\":[{\"state\":{\"data\":{\"amtMaxBuyOrder\":null,\"amtMinSellOrder\":3,\"eCurrency\":1,\"cBuyOrders\":0,\"cSellOrders\":51830,\"rgCompactBuyOrders\":[],\"rgCompactSellOrders\":[3,11059,4,25755]},\"x\":1}]}");</script>"#;
        let book = super::embedded(page, r#"{\"amtMaxBuyOrder\""#).unwrap();
        assert_eq!(book["cSellOrders"], 51830);
        assert_eq!(super::ladder(book.get("rgCompactSellOrders")), vec![(3, 11059), (4, 25755)]);
    }

    #[test]
    fn reads_app_contexts() {
        let page = r#"<script>var g_rgAppContextData = {"753":{"appid":753,"name":"Steam","icon":"https://x/753.jpg","asset_count":12,"rgContexts":{"6":{"asset_count":12,"id":"6","name":"Community"}}},"730":{"appid":730,"name":"Counter-Strike 2","asset_count":40,"rgContexts":{"2":{"asset_count":40,"id":"2","name":"Backpack"}}}};
var g_strInventoryLoadURL = "x";</script>"#;
        let apps = super::parse_app_contexts(page).unwrap();
        assert_eq!(apps.len(), 2);
        assert_eq!(apps[0].app_id, 730);
        assert_eq!(apps[0].contexts, vec![(2, "Backpack".to_string(), 40)]);
        assert_eq!(apps[1].contexts[0].0, 6);
    }

    #[tokio::test]
    async fn cookies_are_host_only_and_redirects_stay_on_steam() {
        use reqwest::cookie::CookieStore;
        use std::io::{Read, Write};
        use std::net::TcpListener;

        let jar = super::build_cookie_jar("76561198000000001%7C%7Ctok", "deadbeef", "");
        for host in super::STEAM_WEB_HOSTS.into_iter().chain([crate::chat_attachments::HOST]) {
            let root: reqwest::Url = format!("https://{host}/market/").parse().unwrap();
            let sub: reqwest::Url = format!("https://evil.{host}/market/").parse().unwrap();
            assert!(jar.cookies(&root).is_some(), "expected cookie on {host}");
            assert!(jar.cookies(&sub).is_none(), "cookie must be host-only, leaked to {sub}");
        }

        for bad in [
            "https://steamcommunity.com.evil.tld/discussions/",
            "https://user@steamcommunity.com/discussions/",
            "http://steamcommunity.com/discussions/",
            "https://steamcommunity.com/app/440/../secret",
            "https://steamcommunity.com/app/440/%2e%2e/secret",
            "https://steamcommunity.com/app/440/%2E./secret",
        ] {
            assert!(super::validate_steam_url(bad, "steamcommunity.com").is_err(), "must reject {bad}");
        }
        assert!(super::validate_steam_url("https://steamcommunity.com/app/440/discussions/", "steamcommunity.com").is_ok());

        // Off-origin redirect from a local server must be blocked by Web.http redirect policy.
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let srv = std::thread::spawn(move || {
            let (mut sock, _) = listener.accept().unwrap();
            let mut buf = [0u8; 1024];
            let _ = sock.read(&mut buf);
            let _ = sock.write_all(
                b"HTTP/1.1 302 Found\r\nLocation: https://steamcommunity.com.evil.tld/steal\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            );
        });
        let http = super::build_web_http(jar).unwrap();
        let err = http.get(format!("http://{addr}/start")).send().await.unwrap_err();
        assert!(err.is_redirect(), "expected redirect policy error, got {err}");
        srv.join().unwrap();
    }
}

/// Fetch a signed-in Steam web page (for features without an API).
pub async fn page(web: &Web, url: &str) -> Result<String, String> {
    let url = validate_steam_url_hosts(url, &STEAM_WEB_HOSTS)?;
    let r = web.http.get(url).send().await.map_err(|e| e.to_string())?;
    let status = r.status();
    let body = r.text().await.map_err(|e| e.to_string())?;
    if !status.is_success() {
        return Err(format!("Steam answered {status}"));
    }
    Ok(body)
}
