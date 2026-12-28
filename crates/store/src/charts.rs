//! The charts of the store: what sells and what is played most, from the
//! public addresses that Steam's own page asks. The lists of a month or a year
//! are pages of their own on the website; only their addresses are here.

use crate::query::{QueryItem, RawItem};
use crate::{Result, StoreClient};
use model::AppId;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use std::collections::HashMap;
use std::time::Duration;

const API: &str = "https://api.steampowered.com";
const DAY: u64 = 86_400;
pub const WEEK: u64 = 7 * DAY;
/// How long Steam's page keeps an answer.
const LIVE_FOR: Duration = Duration::from_secs(300);
const WEEKLY_FOR: Duration = Duration::from_secs(3600);

/// The span of the chart of the Steam Deck, by Steam's number.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Span {
    #[default]
    Week = 1,
    Month = 2,
    Year = 3,
}

/// A page of the charts. A country is empty for the whole world.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Chart {
    #[default]
    Overview,
    /// What sells now. `None`: in the country of the store.
    Selling(Option<String>),
    /// The best sellers of the week that began then (unix seconds).
    Weekly(String, u64),
    /// By the players of this moment, or by those of a day.
    Played { daily: bool },
    Deck(Span),
}

impl Chart {
    /// Its address after `charts/`. The one by daily players has none on the website.
    pub fn path(&self) -> String {
        let place = |c: &str| if c.is_empty() { "global".to_owned() } else { c.to_uppercase() };
        match self {
            Chart::Overview => String::new(),
            Chart::Selling(None) => "topselling".into(),
            Chart::Selling(Some(c)) => format!("topselling/{}", place(c)),
            Chart::Weekly(c, from) => format!("topsellers/{}/{}", place(c), day_text(*from)),
            Chart::Played { daily: false } => "mostplayed".into(),
            Chart::Played { daily: true } => "mostplayed/daily".into(),
            Chart::Deck(Span::Week) => "steamdecktopplayed".into(),
            Chart::Deck(Span::Month) => "steamdecktopplayed/pastmonth".into(),
            Chart::Deck(Span::Year) => "steamdecktopplayed/pastyear".into(),
        }
    }

    /// The chart at this address. `None`: a page that only the website has.
    pub fn from_path(path: &str) -> Option<Self> {
        let place = |c: &str| match c {
            c if c.eq_ignore_ascii_case("global") => Some(String::new()),
            c => (c.len() == 2 && c.bytes().all(|b| b.is_ascii_alphabetic())).then(|| c.to_uppercase()),
        };
        let parts: Vec<&str> = path.split('/').filter(|p| !p.is_empty()).collect();
        Some(match parts[..] {
            [] => Chart::Overview,
            ["topselling"] => Chart::Selling(None),
            ["topselling", c] => Chart::Selling(Some(place(c)?)),
            ["topsellers", c, day] => Chart::Weekly(place(c)?, day_of(day)?),
            ["mostplayed"] => Chart::Played { daily: false },
            ["mostplayed", "daily"] => Chart::Played { daily: true },
            ["steamdecktopplayed"] | ["steamdecktopplayed", "pastweek"] => Chart::Deck(Span::Week),
            ["steamdecktopplayed", "pastmonth"] => Chart::Deck(Span::Month),
            ["steamdecktopplayed", "pastyear"] => Chart::Deck(Span::Year),
            _ => return None,
        })
    }
}

/// "2026-12-15" as unix seconds.
fn day_of(text: &str) -> Option<u64> {
    let mut parts = text.split('-').map(|p| p.parse::<i64>().ok());
    let (y, m, d) = (parts.next()??, parts.next()??, parts.next()??);
    if parts.next().is_some() || !(1970..=9999).contains(&y) || !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    // Years that begin in March have the leap day at their end.
    let (y, m) = if m <= 2 { (y - 1, m + 9) } else { (y, m - 3) };
    let days = 365 * y + y / 4 - y / 100 + y / 400 + (153 * m + 2) / 5 + d - 1 - 719_468;
    u64::try_from(days).ok().map(|d| d * DAY)
}

/// As the website writes a week, without zeros before the numbers.
fn day_text(unix: u64) -> String {
    let (y, m, d) = date(unix);
    format!("{y}-{m}-{d}")
}

/// Year, month and day.
fn date(unix: u64) -> (u64, usize, u64) {
    // Counted up from the first day of 1970: no more than a few steps for a real date.
    let days = unix / DAY;
    let leap = |y: u64| y.is_multiple_of(4) && !y.is_multiple_of(100) || y.is_multiple_of(400);
    let (mut y, mut rest) = (1970, days);
    while rest >= 365 + u64::from(leap(y)) {
        rest -= 365 + u64::from(leap(y));
        y += 1;
    }
    let mut m = 0;
    let lengths = [31, 28 + u64::from(leap(y)), 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    while rest >= lengths[m] {
        rest -= lengths[m];
        m += 1;
    }
    (y, m + 1, rest + 1)
}

/// The last three months with a chart, the newest first: when each began and
/// its address. Steam publishes a month on the 15th of the next one, at 10 in
/// the morning in California, which is 18 o'clock UTC in winter.
fn months(now: u64) -> Vec<(u64, String)> {
    const NAMES: [&str; 12] = ["january", "february", "march", "april", "may", "june", "july", "august", "september", "october", "november", "december"];
    let (y, m, _) = date(now.saturating_sub(14 * DAY + 18 * 3600));
    let newest = y * 12 + m as u64 - 2;
    (0..3).map(|i| (newest - i).max(1970 * 12)).filter_map(|n| Some((day_of(&format!("{}-{}-1", n / 12, n % 12 + 1))?, format!("{}_{}", NAMES[(n % 12) as usize], n / 12)))).collect()
}

/// A name as an alphabet orders it: "États-Unis" stands before "Finlande".
/// shortcut: only the letters of Aurora's own languages; Chinese names stay in
/// the order of their characters, which is not that of their sounds.
fn plain(name: &str) -> String {
    let letter = |c| match c {
        'á' | 'à' | 'â' | 'ä' => 'a',
        'ç' => 'c',
        'é' | 'è' | 'ê' | 'ë' => 'e',
        'í' | 'î' | 'ï' => 'i',
        'ñ' => 'n',
        'ó' | 'ô' | 'ö' => 'o',
        'ú' | 'ù' | 'û' | 'ü' => 'u',
        'ё' => 'е',
        c => c,
    };
    name.to_lowercase().chars().map(letter).collect()
}

/// How the place in a list changed since the list before.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Change {
    /// Nobody knows.
    #[default]
    None,
    New,
    /// It was in the list in an earlier week.
    Returning,
    /// Places up, or down when negative.
    By(i32),
}

impl Change {
    fn of(rank: u32, before: Option<i64>, first: bool) -> Self {
        match before {
            Some(before @ 1..=100) => Change::By(before as i32 - rank as i32),
            _ if first => Change::New,
            _ => Change::Returning,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct Entry {
    pub rank: u32,
    pub item: QueryItem,
    /// The store does not sell it in the country of the account.
    pub away: bool,
    pub change: Change,
    /// Weeks in the list, one after the other.
    pub weeks: u32,
    pub now: u64,
    pub peak: u64,
    /// Steam's category for the Steam Deck: 3 verified, 2 playable, 1 unsupported.
    pub deck: u32,
    /// The wide picture that the library shows over it, or an empty text.
    pub hero: String,
}

/// What the list at the left of the pages names.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Index {
    /// When the newest week began.
    pub week: u64,
    /// The newest months: when each began and its address.
    pub months: Vec<(u64, String)>,
    /// The games of the newest one.
    pub month: Vec<AppId>,
    pub years: Vec<u64>,
    /// Code and name of the countries with a list of their own.
    pub countries: Vec<(String, String)>,
}

/// How many people were signed in.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Online {
    /// Unix seconds and people, over the last two days.
    pub history: Vec<(u64, u64)>,
    pub peak: u64,
    pub now: u64,
}

#[derive(Deserialize)]
struct Answer<T> {
    response: T,
}

#[derive(Deserialize)]
struct Ranks {
    #[serde(default)]
    start_date: u64,
    #[serde(default = "Vec::new")]
    ranks: Vec<Rank>,
}

#[derive(Deserialize)]
struct Rank {
    #[serde(default)]
    rank: u32,
    #[serde(default)]
    appid: AppId,
    item: Option<serde_json::Value>,
    /// Below 1 when it was not in the list.
    last_week_rank: Option<i64>,
    last_period_rank: Option<i64>,
    #[serde(default)]
    consecutive_weeks: u32,
    #[serde(default)]
    first_top100: bool,
    #[serde(default)]
    concurrent_in_game: u64,
    #[serde(default)]
    peak_in_game: u64,
}

/// A game as the store lists it, with what only the charts look at.
#[derive(Default)]
struct Listed {
    item: QueryItem,
    visible: bool,
    deck: u32,
    hero: String,
}

impl From<serde_json::Value> for Listed {
    fn from(v: serde_json::Value) -> Self {
        let text = |name: &str| v["assets"][name].as_str();
        let hero = text("asset_url_format").zip(text("library_hero")).map(|(folder, file)| crate::query::picture(folder, file)).unwrap_or_default();
        let (visible, deck) = (v["visible"].as_bool() == Some(true), v["platforms"]["steam_deck_compat_category"].as_u64().unwrap_or(0) as u32);
        let item = serde_json::from_value::<RawItem>(v).map(QueryItem::from);
        Self { visible: visible && item.is_ok(), item: item.unwrap_or_default(), deck, hero }
    }
}

#[derive(Deserialize)]
struct Found {
    #[serde(default = "Vec::new")]
    ids: Vec<Id>,
}

#[derive(Deserialize)]
struct Id {
    #[serde(default)]
    appid: AppId,
}

#[derive(Deserialize)]
struct Releases {
    #[serde(default = "Vec::new")]
    top_combined_app_and_dlc_releases: Vec<Id>,
}

#[derive(Deserialize)]
struct Countries {
    #[serde(default = "Vec::new")]
    countries: Vec<Country>,
}

#[derive(Deserialize)]
struct Country {
    country_code: String,
    name: String,
}

#[derive(Deserialize)]
struct Line {
    #[serde(default = "Vec::new")]
    data: Vec<(u64, u64)>,
}

/// The entries in their order. `change`: the list says how the places changed.
fn entries(ranks: Vec<Rank>, change: bool) -> Vec<Entry> {
    let mut list: Vec<Entry> = ranks
        .into_iter()
        .map(|r| {
            let mut listed = r.item.map(Listed::from).unwrap_or_default();
            listed.item.app_id = r.appid;
            // Only the best sellers tell a new game from one that is back.
            let first = r.first_top100 || r.consecutive_weeks == 0;
            let change = if change { Change::of(r.rank, r.last_week_rank.or(r.last_period_rank), first) } else { Change::None };
            Entry { rank: r.rank, item: listed.item, away: !listed.visible, change, weeks: r.consecutive_weeks, now: r.concurrent_in_game, peak: r.peak_in_game, deck: listed.deck, hero: listed.hero }
        })
        .collect();
    list.sort_by_key(|e| e.rank);
    list
}

/// The list of this moment beside the one of a week: what changed since then.
fn since(now: &[AppId], mut items: HashMap<AppId, Listed>, week: &[Rank]) -> Vec<Entry> {
    let before: HashMap<AppId, &Rank> = week.iter().map(|r| (r.appid, r)).collect();
    now.iter()
        .enumerate()
        .map(|(i, id)| {
            let rank = i as u32 + 1;
            let old = before.get(id);
            let mut listed = items.remove(id).unwrap_or_default();
            listed.item.app_id = *id;
            let change = if week.is_empty() { Change::None } else { Change::of(rank, old.map(|r| r.rank.into()), true) };
            Entry { rank, item: listed.item, away: !listed.visible, change, weeks: old.map_or(0, |r| r.consecutive_weeks) + 1, hero: listed.hero, ..Default::default() }
        })
        .collect()
}

impl StoreClient {
    fn context(&self) -> serde_json::Value {
        serde_json::json!({ "language": self.language, "country_code": self.country.to_uppercase() })
    }

    async fn chart_answer<T: DeserializeOwned>(&self, method: &str, input: serde_json::Value, keep: Duration) -> Result<T> {
        let request = self.http.get(format!("{API}/{method}/v1/")).query(&[("input_json", input.to_string())]);
        Ok(self.cached_json::<Answer<T>>(request, keep).await?.response)
    }

    async fn weekly(&self, country: &str, from: Option<u64>, count: u32) -> Result<Ranks> {
        let mut input = serde_json::json!({
            "country_code": country.to_uppercase(),
            "context": self.context(),
            "data_request": { "include_basic_info": true, "include_assets": true, "include_release": true },
            "page_start": 0,
            "page_count": count,
        });
        if let Some(from) = from {
            input["start_date"] = from.into();
        }
        self.chart_answer("IStoreTopSellersService/GetWeeklyTopSellers", input, WEEKLY_FOR).await
    }

    /// The weeks, months, years and countries there are charts of. `now`: unix seconds.
    pub async fn chart_index(&self, now: u64) -> Result<Index> {
        let week = self.weekly("", None, 1).await?.start_date;
        let months = months(now);
        let request = self.http.get(format!("{API}/ISteamChartsService/GetMonthTopAppReleases/v1/")).query(&[("rtime_month", months.first().map_or(0, |m| m.0))]);
        // The week is worth showing without the pictures of the month or the names of the countries.
        let month = self.cached_json::<Answer<Releases>>(request, WEEKLY_FOR).await.map(|a| a.response.top_combined_app_and_dlc_releases).unwrap_or_default();
        let month = month.into_iter().map(|i| i.appid).filter(|id| *id != 0).collect();
        let language = serde_json::json!({ "language": self.language });
        let found = self.chart_answer::<Countries>("IStoreTopSellersService/GetCountryList", language, WEEKLY_FOR).await.map(|a| a.countries).unwrap_or_default();
        let mut countries: Vec<_> = found.into_iter().map(|c| (c.country_code, c.name)).collect();
        countries.sort_by_cached_key(|c| plain(&c.1));
        // No public address lists the pages of the years. The one of a year comes at its end or after it.
        let last = date(now).0 - 1;
        Ok(Index { week, months, month, years: (0..3).map(|i| last - i).collect(), countries })
    }

    /// The first 100 of a chart, or the first `count` of what sells now.
    pub async fn chart(&self, chart: &Chart, count: u32) -> Result<Vec<Entry>> {
        let shown = serde_json::json!({ "include_basic_info": true, "include_assets": true, "include_release": true, "include_platforms": true });
        let input = serde_json::json!({ "context": self.context(), "data_request": shown });
        match chart {
            Chart::Overview => Ok(Vec::new()),
            Chart::Weekly(country, from) => Ok(entries(self.weekly(country, Some(*from), 100).await?.ranks, true)),
            Chart::Played { daily: false } => Ok(entries(self.chart_answer::<Ranks>("ISteamChartsService/GetGamesByConcurrentPlayers", input, LIVE_FOR).await?.ranks, false)),
            Chart::Played { daily: true } => Ok(entries(self.chart_answer::<Ranks>("ISteamChartsService/GetMostPlayedGames", input, WEEKLY_FOR).await?.ranks, true)),
            Chart::Deck(span) => {
                let mut input = input;
                input["top_played_period"] = (*span as u32).into();
                Ok(entries(self.chart_answer::<Ranks>("ISteamChartsService/GetMostPlayedSteamDeckGames", input, WEEKLY_FOR).await?.ranks, true))
            }
            Chart::Selling(country) => self.selling(country.as_deref().unwrap_or(&self.country), count).await,
        }
    }

    async fn selling(&self, country: &str, count: u32) -> Result<Vec<Entry>> {
        // The whole world has an order of its own, without a country.
        let (sort, place) = if country.is_empty() { (11, &self.country[..]) } else { (10, country) };
        let input = serde_json::json!({
            "query_name": "Aurora",
            "query": { "start": 0, "count": count, "sort": sort, "filters": { "type_filters": { "include_apps": true, "include_hardware": false } } },
            "context": { "language": self.language, "country_code": place.to_uppercase() },
        });
        let found = self.chart_answer::<Found>("IStoreQueryService/Query", input, LIVE_FOR).await?;
        let now: Vec<AppId> = found.ids.into_iter().map(|i| i.appid).filter(|id| *id != 0).collect();
        // The prices are those of the account's own country.
        let ids = now.iter().map(|id| serde_json::json!({ "appid": id })).collect();
        let listed: Vec<serde_json::Value> = self.get_items(ids, serde_json::json!({ "include_basic_info": true, "include_assets": true, "include_release": true })).await?;
        let items = listed.into_iter().map(Listed::from).map(|l| (l.item.app_id, l)).collect();
        // Steam's page compares with the week before the newest one. Without
        // that list, which not every country has, nobody knows what changed.
        let week = match self.weekly(country, None, 1).await {
            Ok(newest) => self.weekly(country, Some(newest.start_date.saturating_sub(WEEK)), 100).await.map(|w| w.ranks).unwrap_or_default(),
            Err(_) => Vec::new(),
        };
        Ok(since(&now, items, &week))
    }

    /// How many people are and were signed in to Steam.
    pub async fn online(&self) -> Result<Online> {
        let lines: Vec<Line> = self.cached_json(self.http.get("https://store.steampowered.com/stats/userdata.json"), LIVE_FOR).await?;
        let history: Vec<(u64, u64)> = lines.into_iter().next().map(|l| l.data).unwrap_or_default().into_iter().map(|(ms, n)| (ms / 1000, n)).collect();
        Ok(Online { peak: history.iter().map(|p| p.1).max().unwrap_or(0), now: history.last().map_or(0, |p| p.1), history })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_chart_has_the_address_of_steams_page() {
        let charts = [
            (Chart::Overview, ""),
            (Chart::Selling(None), "topselling"),
            (Chart::Selling(Some("FR".into())), "topselling/FR"),
            (Chart::Selling(Some(String::new())), "topselling/global"),
            (Chart::Weekly("FR".into(), 1_797_292_800), "topsellers/FR/2026-12-15"),
            (Chart::Weekly(String::new(), 1_582_934_400), "topsellers/global/2020-2-29"),
            (Chart::Played { daily: false }, "mostplayed"),
            (Chart::Played { daily: true }, "mostplayed/daily"),
            (Chart::Deck(Span::Week), "steamdecktopplayed"),
            (Chart::Deck(Span::Year), "steamdecktopplayed/pastyear"),
        ];
        for (chart, path) in charts {
            assert_eq!(chart.path(), path);
            assert_eq!(Chart::from_path(path), Some(chart));
        }
        assert_eq!(Chart::from_path("topsellers/fr/2026-12-01/"), Some(Chart::Weekly("FR".into(), 1_796_083_200)));
        for path in ["topnewreleases/november_2026", "bestofyear/2025", "support", "topselling/france", "topsellers/FR/2026-13-1", "topsellers/FR/x"] {
            assert_eq!(Chart::from_path(path), None, "{path}");
        }
    }

    #[test]
    fn an_accent_does_not_move_a_country() {
        let mut names = ["États-Unis", "Turquie", "Suède", "Suisse", "Finlande", "Espagne", "Thaïlande", "Tchéquie"];
        names.sort_by_cached_key(|n| plain(n));
        assert_eq!(names, ["Espagne", "États-Unis", "Finlande", "Suède", "Suisse", "Tchéquie", "Thaïlande", "Turquie"]);
    }

    const RANKS: &str = r#"{"start_date":1797292800,"ranks":[
        {"rank":2,"appid":20,"item":{"appid":20,"name":"B","visible":true,"is_free":true,"platforms":{"windows":true,"steam_deck_compat_category":3},
            "assets":{"asset_url_format":"steam/apps/20/${FILENAME}?t=1","library_hero":"ab/library_hero.jpg"}},"last_week_rank":1,"consecutive_weeks":7},
        {"rank":1,"appid":10,"item":{"appid":10,"name":"A","visible":false},"last_week_rank":4,"consecutive_weeks":18},
        {"rank":3,"appid":30,"item":{"appid":30,"name":"C","visible":true},"consecutive_weeks":1,"first_top100":true},
        {"rank":4,"appid":40,"last_week_rank":0,"consecutive_weeks":1}]}"#;

    #[test]
    fn a_weekly_list_is_read_with_what_changed() {
        let list = entries(serde_json::from_str::<Ranks>(RANKS).unwrap().ranks, true);
        assert_eq!(list.iter().map(|e| (e.item.name.as_str(), e.away, e.change, e.weeks, e.deck)).collect::<Vec<_>>(), [
            ("A", true, Change::By(3), 18, 0),
            ("B", false, Change::By(-1), 7, 3),
            ("C", false, Change::New, 1, 0),
            ("", true, Change::Returning, 1, 0),
        ]);
        assert!(list[1].item.is_free && list[1].item.platforms.0 && list[3].item.app_id == 40);
        assert!(list[1].hero.ends_with("steam/apps/20/ab/library_hero.jpg?t=1") && list[0].hero.is_empty(), "{}", list[1].hero);
    }

    #[test]
    fn what_sells_now_is_compared_with_the_week_before() {
        let week = serde_json::from_str::<Ranks>(RANKS).unwrap().ranks;
        let item = |id| (id, Listed { item: QueryItem { app_id: id, ..Default::default() }, visible: true, ..Default::default() });
        let list = since(&[20, 50, 10], [item(20), item(50)].into(), &week);
        assert_eq!(list.iter().map(|e| (e.rank, e.item.app_id, e.away, e.change, e.weeks)).collect::<Vec<_>>(), [
            (1, 20, false, Change::By(1), 8),
            (2, 50, false, Change::New, 1),
            (3, 10, true, Change::By(-2), 19),
        ]);
        assert_eq!(since(&[20], HashMap::new(), &[])[0].change, Change::None);
    }

    #[test]
    fn a_month_has_its_chart_from_the_middle_of_the_next_one() {
        let names = |day: &str, hours: u64| months(day_of(day).unwrap() + hours * 3600).into_iter().map(|m| m.1).collect::<Vec<_>>();
        assert_eq!(names("2026-12-15", 19), ["november_2026", "october_2026", "september_2026"]);
        assert_eq!(names("2026-12-15", 17), ["october_2026", "september_2026", "august_2026"]);
        assert_eq!(names("2027-1-20", 0), ["december_2026", "november_2026", "october_2026"]);
        assert_eq!(names("2027-2-1", 0), ["december_2026", "november_2026", "october_2026"]);
        assert_eq!(months(day_of("2026-12-27").unwrap())[0].0, 1_793_491_200);
    }

    /// Asks Steam: `cargo test -p store -- --ignored charts_answer`.
    #[tokio::test]
    #[ignore]
    async fn charts_answer() {
        let api = StoreClient::default().with_locale("fr", "french");
        let index = api.chart_index(std::time::SystemTime::UNIX_EPOCH.elapsed().unwrap().as_secs()).await.unwrap();
        assert!(index.week > 0 && index.month.len() > 20 && index.countries.len() > 20, "{index:?}");
        for chart in [Chart::Selling(None), Chart::Selling(Some(String::new())), Chart::Weekly("FR".into(), index.week), Chart::Played { daily: false }, Chart::Played { daily: true }, Chart::Deck(Span::Month)] {
            let list = api.chart(&chart, 100).await.unwrap();
            let priced = list.iter().filter(|e| !e.away && (e.item.price.final_.is_some() || e.item.is_free)).count();
            println!("{chart:?}: {} entries, {priced} with a price, first {:?} {:?} {}", list.len(), list[0].item.name, list[0].change, list[0].now);
            assert!(list.len() > 90 && priced > 60);
        }
        let online = api.online().await.unwrap();
        println!("{} now, {} at most, {} points", online.now, online.peak, online.history.len());
        assert!(online.history.len() > 100 && online.peak >= online.now);
    }
}
