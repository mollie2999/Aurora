//! Price comparison from GG.deals' official API (https://gg.deals/api/prices/).
//! Each user supplies their own free API key. Data is shown unmodified and
//! credited to GG.deals, as its terms ask.

use crate::{Error, Result, StoreClient, html};
use model::AppId;
use serde::Deserialize;
use std::collections::HashMap;

const API: &str = "https://api.gg.deals/v1/prices/by-steam-app-id/";
/// GG.deals says its price data is updated hourly.
const PRICES_FOR: std::time::Duration = std::time::Duration::from_secs(60 * 60);
/// The API accepts at most this many Steam app ids in one request.
const BATCH: usize = 100;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Prices {
    /// Current lowest official-store price in minor units (cents).
    pub current_retail: Option<u64>,
    /// Current lowest keyshop price in minor units (cents).
    pub current_keyshops: Option<u64>,
    /// Historical lowest official-store price in minor units (cents).
    pub historical_retail: Option<u64>,
    /// Historical lowest keyshop price in minor units (cents).
    pub historical_keyshops: Option<u64>,
    /// ISO currency for every price above (for example AUD).
    pub currency: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GamePrices {
    pub title: String,
    /// The GG.deals page for this game. Every price link opens this page:
    /// GG.deals' terms don't allow API links straight to retailers or keyshops.
    pub url: String,
    pub prices: Prices,
}

/// Whole percent that `cents` undercuts Steam's current price, rounded down so
/// it never overstates. `None` unless it is at least 1% cheaper in the same currency.
pub fn percent_below(cents: u64, currency: &str, steam: &crate::Price) -> Option<u64> {
    let full = steam.final_.filter(|&p| p > 0 && steam.currency == currency)?;
    let percent = full.checked_sub(cents)?.saturating_mul(100) / full;
    (percent > 0).then_some(percent)
}

/// The GG.deals region for a Steam store country. GG.deals covers fewer
/// regions than Steam, so unsupported countries return `None` rather than
/// silently showing prices for the wrong currency.
pub fn region(country: &str) -> Option<&'static str> {
    // Directly documented regions, then Eurozone countries without their own
    // GG.deals region. `eu` is not used for non-Eurozone countries: their
    // currency (and often tax/VAT pricing) differs.
    Some(match country.to_ascii_lowercase().as_str() {
        "au" => "au",
        "be" => "be",
        "br" => "br",
        "ca" => "ca",
        "ch" => "ch",
        "de" => "de",
        "dk" => "dk",
        "es" => "es",
        "fi" => "fi",
        "fr" => "fr",
        "gb" => "gb",
        "ie" => "ie",
        "it" => "it",
        "nl" => "nl",
        "no" => "no",
        "pl" => "pl",
        "se" => "se",
        "us" => "us",
        "at" | "bg" | "cy" | "ee" | "gr" | "hr" | "lv" | "lt" | "lu" | "mt" | "pt" | "sk" | "si" => "eu",
        _ => return None,
    })
}

/// Current and historical low prices for a batch of Steam app ids. A game
/// GG.deals doesn't know is `Some(id) -> None`, not an error.
pub(crate) async fn prices(client: &StoreClient, key: &str, ids: &[AppId]) -> Result<HashMap<AppId, Option<GamePrices>>> {
    let Some(region) = region(&client.country) else {
        return Err(Error::UnsupportedRegion);
    };
    let mut out = HashMap::new();
    for batch in batches(ids) {
        let joined = batch.iter().map(|id| id.to_string()).collect::<Vec<_>>().join(",");
        let request = client.http.get(API).query(&[("ids", joined.as_str()), ("key", key), ("region", region)]);
        let raw: RawResponse = client.cached_json(request, PRICES_FOR).await.map_err(redact_key)?;
        let mut parsed = parse_response(raw).map_err(|e| scrub_key(e, key))?;
        for id in batch {
            out.insert(id, parsed.remove(&id).unwrap_or(None));
        }
    }
    Ok(out)
}

/// Sorted, deduplicated ids in API-sized chunks. Canonical ordering makes
/// repeat requests hit the same disk-cache entry.
fn batches(ids: &[AppId]) -> Vec<Vec<AppId>> {
    let mut ids = ids.to_vec();
    ids.sort_unstable();
    ids.dedup();
    ids.chunks(BATCH).map(<[_]>::to_vec).collect()
}

#[derive(Debug, Deserialize)]
struct RawResponse {
    #[serde(default)]
    success: bool,
    #[serde(default)]
    data: serde_json::Value,
}

fn parse_response(raw: RawResponse) -> Result<HashMap<AppId, Option<GamePrices>>> {
    if !raw.success {
        let message = raw.data.pointer("/message").and_then(serde_json::Value::as_str).unwrap_or("the request was rejected");
        return Err(Error::GgDeals(message.to_string()));
    }
    let data = raw.data.as_object().ok_or_else(|| Error::GgDeals("unexpected response".into()))?;
    let mut out = HashMap::new();
    for (key, value) in data {
        let Ok(id) = key.parse::<AppId>() else { continue };
        out.insert(id, parse_game(value));
    }
    Ok(out)
}

fn parse_game(value: &serde_json::Value) -> Option<GamePrices> {
    if value.is_null() {
        return None;
    }
    let prices = value.get("prices")?;
    Some(GamePrices {
        title: value.get("title").and_then(serde_json::Value::as_str).unwrap_or_default().to_string(),
        url: value.get("url").and_then(serde_json::Value::as_str).and_then(html::valid_http_url).unwrap_or_else(|| "https://gg.deals/".into()),
        prices: Prices {
            current_retail: price(prices, "currentRetail"),
            current_keyshops: price(prices, "currentKeyshops"),
            historical_retail: price(prices, "historicalRetail"),
            historical_keyshops: price(prices, "historicalKeyshops"),
            currency: prices.get("currency").and_then(serde_json::Value::as_str).unwrap_or_default().to_string(),
        },
    })
}

fn price(prices: &serde_json::Value, key: &str) -> Option<u64> {
    minor_units(prices.get(key)?.as_str()?)
}

/// A decimal-string price ("59.70") in exact minor units (5970). Strings
/// with more precision than a cent, signs, grouping or other malformed input
/// mean "no usable offer" rather than a silently rounded price.
fn minor_units(text: &str) -> Option<u64> {
    let text = text.trim();
    let (whole, fraction) = text.split_once('.').map_or((text, ""), |(w, f)| (w, f));
    if whole.is_empty() || !whole.bytes().all(|b| b.is_ascii_digit()) || fraction.len() > 2 || !fraction.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    if text.contains('.') && fraction.is_empty() {
        return None;
    }
    let whole = whole.parse::<u64>().ok()?;
    let fraction = match fraction.len() {
        0 => 0,
        1 => (fraction.as_bytes()[0] - b'0') as u64 * 10,
        _ => fraction.parse::<u64>().ok()?,
    };
    whole.checked_mul(100)?.checked_add(fraction)
}

/// Remove the key if an API error ever echoes it back (including in
/// URL-encoded form). Normal GG.deals errors don't, but user-visible text must
/// never leak a credential.
fn scrub_key(error: Error, key: &str) -> Error {
    let Error::GgDeals(message) = error else { return error };
    if key.is_empty() {
        return Error::GgDeals(message);
    }
    let encoded = percent_encode(key);
    Error::GgDeals(message.replace(key, "[redacted]").replace(&encoded, "[redacted]"))
}

fn percent_encode(text: &str) -> String {
    let mut out = String::new();
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// Turn transport errors into messages that cannot contain the API key.
/// reqwest errors often include the full request URL, and the key is a query
/// parameter, so the original error text must not reach the UI.
fn redact_key(error: Error) -> Error {
    match error {
        Error::Http(e) => {
            let detail = if let Some(status) = e.status() {
                format!("HTTP {status}")
            } else if e.is_timeout() {
                "the request timed out".to_string()
            } else if e.is_connect() {
                "couldn't connect".to_string()
            } else {
                "network error".to_string()
            };
            Error::GgDeals(detail)
        }
        Error::Json(_) => Error::GgDeals("invalid response".into()),
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::{batches, minor_units, parse_response, percent_below, region, scrub_key};
    use serde_json::json;

    fn fixture() -> serde_json::Value {
        json!({
            "success": true,
            "data": {
                "1091500": {
                    "title": "Cyberpunk 2077",
                    "url": "https://gg.deals/game/cyberpunk-2077/",
                    "prices": {
                        "currentRetail": "59.70",
                        "currentKeyshops": "35.20",
                        "historicalRetail": "29.99",
                        "historicalKeyshops": "20.10",
                        "currency": "AUD"
                    }
                },
                "424242": null,
                "515151": {
                    "title": "Sparse",
                    "url": "https://gg.deals/game/sparse/",
                    "prices": {
                        "currentRetail": null,
                        "currentKeyshops": "0.00",
                        "historicalRetail": "not-a-price",
                        "historicalKeyshops": null,
                        "currency": "AUD"
                    }
                }
            }
        })
    }

    #[test]
    fn parses_documented_prices_and_unknown_games() {
        let parsed = parse_response(serde_json::from_value(fixture()).unwrap()).unwrap();
        let game = parsed[&1091500].as_ref().unwrap();
        assert_eq!(game.title, "Cyberpunk 2077");
        assert_eq!(game.url, "https://gg.deals/game/cyberpunk-2077/");
        assert_eq!(game.prices.current_retail, Some(5970));
        assert_eq!(game.prices.current_keyshops, Some(3520));
        assert_eq!(game.prices.historical_retail, Some(2999));
        assert_eq!(game.prices.historical_keyshops, Some(2010));
        assert_eq!(game.prices.currency, "AUD");
        assert_eq!(parsed[&424242], None);

        let sparse = parsed[&515151].as_ref().unwrap();
        assert_eq!(sparse.prices.current_retail, None);
        assert_eq!(sparse.prices.current_keyshops, Some(0));
        assert_eq!(sparse.prices.historical_retail, None);
        assert_eq!(sparse.prices.historical_keyshops, None);
    }

    #[test]
    fn compares_only_cheaper_prices_in_the_same_currency() {
        let steam = crate::Price { final_: Some(5600), currency: "AUD".into(), ..Default::default() };
        assert_eq!(percent_below(3475, "AUD", &steam), Some(37));
        assert_eq!(percent_below(5600, "AUD", &steam), None);
        assert_eq!(percent_below(5599, "AUD", &steam), None);
        assert_eq!(percent_below(9000, "AUD", &steam), None);
        assert_eq!(percent_below(3475, "USD", &steam), None);
        assert_eq!(percent_below(0, "AUD", &crate::Price::default()), None);
    }

    #[test]
    fn parses_decimal_strings_exactly() {
        assert_eq!(minor_units("59.70"), Some(5970));
        assert_eq!(minor_units("0.00"), Some(0));
        assert_eq!(minor_units("7"), Some(700));
        assert_eq!(minor_units("7.5"), Some(750));
        assert_eq!(minor_units("bad"), None);
        assert_eq!(minor_units("1.005"), None);
        assert_eq!(minor_units("-1.00"), None);
        assert_eq!(minor_units("1."), None);
    }

    #[test]
    fn redacts_keys_from_error_text() {
        let error = super::Error::GgDeals("bad key secret+key at https://api.gg.deals/?key=secret%2Bkey".into());
        let text = scrub_key(error, "secret+key").to_string();
        assert!(!text.contains("secret+key"));
        assert!(!text.contains("secret%2Bkey"));
        assert!(text.contains("[redacted]"));
    }

    #[test]
    fn logical_failures_are_errors() {
        let error = parse_response(serde_json::from_value(json!({
            "success": false,
            "data": {"name": "Bad Request", "message": "Invalid key.", "code": 400, "status": 400}
        }))
        .unwrap())
        .unwrap_err();
        assert!(error.to_string().contains("Invalid key"));
    }

    #[test]
    fn maps_only_supported_regions() {
        assert_eq!(region("au"), Some("au"));
        assert_eq!(region("AU"), Some("au"));
        assert_eq!(region("us"), Some("us"));
        assert_eq!(region("at"), Some("eu"));
        assert_eq!(region("pt"), Some("eu"));
        assert_eq!(region("de"), Some("de"));
        assert_eq!(region("jp"), None);
        assert_eq!(region("kz"), None);
    }

    #[test]
    fn canonicalizes_and_chunks_ids() {
        let mut ids: Vec<u32> = (0..150).collect();
        ids.extend(0..150);
        ids.reverse();
        let batches = batches(&ids);
        assert_eq!(batches.len(), 2);
        assert_eq!(batches[0].len(), 100);
        assert_eq!(batches[1].len(), 50);
        assert!(batches[0].windows(2).all(|w| w[0] < w[1]));
        assert_eq!(batches[0][0], 0);
        assert_eq!(batches[1][0], 100);
    }
}
