//! The results page of the store: every match of a search or of a maker, 50 at
//! a time, narrowed and sorted by Steam. It answers with the rows as HTML, of
//! which only the ids are read. The games come from `GetItems`.

use crate::{Result, StoreClient, html, query::QueryItem};
use model::AppId;

/// How many results Steam sends at a time.
pub const PAGE: u32 = 50;

/// The order of the results. The first is Steam's own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Order {
    #[default]
    Relevance,
    Released,
    Name,
    PriceLow,
    PriceHigh,
    Reviews,
}

impl Order {
    pub const ALL: [Order; 6] = [Order::Relevance, Order::Released, Order::Name, Order::PriceLow, Order::PriceHigh, Order::Reviews];

    fn id(self) -> &'static str {
        match self {
            Order::Relevance => "",
            Order::Released => "Released_DESC",
            Order::Name => "Name_ASC",
            Order::PriceLow => "Price_ASC",
            Order::PriceHigh => "Price_DESC",
            Order::Reviews => "Reviews_DESC",
        }
    }
}

/// Lists of the store that a search can be kept to, as Steam names them.
const LISTS: [&str; 5] = ["popularnew", "topsellers", "globaltopsellers", "comingsoon", "popularcomingsoon"];

/// The filters with several values, by the names of Steam's parameters.
pub const PICKS: [&str; 9] = ["supportedlang", "category1", "category3", "category2", "controllersupport", "accessibility", "deck_compatibility", "vrsupport", "os"];

/// What to look for, and what the filters beside the results are set to.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Search {
    pub term: String,
    /// The games of one maker or series: "developer", "publisher" or "franchise", and the name.
    pub maker: Option<(String, String)>,
    /// One of the lists of the store, or "" for everything.
    pub list: &'static str,
    /// Hundredths. `Some(0)`: only free ones.
    pub max_price: Option<u32>,
    pub on_sale: bool,
    pub no_free: bool,
    pub tags: Vec<u32>,
    /// Games with one of these tags are left out.
    pub not_tags: Vec<u32>,
    /// What is ticked in the other filters: one of [`PICKS`] and a value of it, in the order of the clicks.
    pub picks: Vec<(&'static str, String)>,
    pub order: Order,
    /// Also the games that Steam leaves out while nobody is signed in: those
    /// for adults only, and those with much nudity.
    pub adult: bool,
}

impl Search {
    pub fn is_picked(&self, param: &str, value: &str) -> bool {
        self.picks.iter().any(|p| p.0 == param && p.1 == value)
    }

    /// Tick a value or take it away. One kind of Spanish brings the other, as on Steam's page.
    pub fn pick(&mut self, param: &'static str, value: &str, on: bool) {
        self.picks.retain(|p| !(p.0 == param && p.1 == value));
        if on {
            self.picks.push((param, value.to_owned()));
            let other = match (param, value) {
                ("supportedlang", "spanish") => "latam",
                ("supportedlang", "latam") => "spanish",
                _ => return,
            };
            if !self.is_picked(param, other) {
                self.picks.push((param, other.to_owned()));
            }
        }
    }

    /// The parameters of Steam's address for it.
    pub fn params(&self) -> Vec<(&str, String)> {
        let mut out = Vec::new();
        let mut set = |name, value: String| {
            if !value.is_empty() {
                out.push((name, value));
            }
        };
        let flag = |on: bool| if on { "1".to_owned() } else { String::new() };
        let ids = |tags: &[u32]| tags.iter().map(u32::to_string).collect::<Vec<_>>().join(",");
        set("term", self.term.clone());
        set("filter", self.list.into());
        set("maxprice", self.max_price.map(|max| if max == 0 { "free".into() } else { (max / 100).to_string() }).unwrap_or_default());
        set("specials", flag(self.on_sale));
        set("hidef2p", flag(self.no_free));
        set("tags", ids(&self.tags));
        set("untags", ids(&self.not_tags));
        for param in PICKS {
            set(param, self.picks.iter().filter(|p| p.0 == param).map(|p| p.1.as_str()).collect::<Vec<_>>().join(","));
        }
        set("sort_by", self.order.id().into());
        set("ignore_preferences", flag(self.adult));
        out.extend(self.maker.as_ref().map(|(kind, name)| (kind.as_str(), name.clone())));
        out
    }

    /// The search behind an address with [`Self::params`]. What is not known is left out.
    pub fn from_params<K: AsRef<str>, V: AsRef<str>>(params: impl IntoIterator<Item = (K, V)>) -> Self {
        let mut search = Self::default();
        for (name, value) in params {
            let (name, value) = (name.as_ref(), value.as_ref());
            let ids = || value.split(',').filter_map(|n| n.parse().ok()).collect();
            match name {
                "term" => search.term = value.to_owned(),
                "developer" | "publisher" | "franchise" if !value.is_empty() => search.maker = Some((name.to_owned(), value.to_owned())),
                "filter" => search.list = LISTS.into_iter().find(|l| *l == value).unwrap_or(""),
                "maxprice" => search.max_price = if value == "free" { Some(0) } else { value.parse::<u32>().ok().and_then(|n| n.checked_mul(100)) },
                "specials" => search.on_sale = value == "1",
                "hidef2p" => search.no_free = value == "1",
                "tags" => search.tags = ids(),
                "untags" => search.not_tags = ids(),
                "sort_by" => search.order = Order::ALL.into_iter().find(|o| o.id() == value).unwrap_or_default(),
                "ignore_preferences" => search.adult = value == "1",
                _ => {
                    if let Some(param) = PICKS.into_iter().find(|p| *p == name) {
                        search.picks.extend(value.split(',').filter(|v| !v.is_empty()).map(|v| (param, v.to_owned())));
                    }
                }
            }
        }
        search
    }
}

/// One of the filters of Steam's page: the parameter it sets and its values
/// with their words, in the language of the page.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Group {
    pub param: &'static str,
    pub title: String,
    pub choices: Vec<(String, String)>,
}

/// What Steam says about all results of a search together.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Facts {
    /// The most frequent tags and how many of the results have each.
    pub tags: Vec<(u32, u64)>,
    /// How many games Steam left out for what they contain.
    pub left_out: u64,
    /// How many of the results have each class for the Steam Deck: 3 verified, 2 playable.
    pub deck: Vec<(u32, u64)>,
}

impl StoreClient {
    /// The ids on the results page for `params` from place `start`, and how many there are in all.
    pub(crate) async fn results_page(&self, params: &[(&str, String)], start: u32) -> Result<(Vec<AppId>, u64)> {
        let body = self.results_html(params, &[("json", "1"), ("infinite", "1")], start).await?;
        let answer: Answer = serde_json::from_str(&body)?;
        Ok((row_ids(&answer.results_html), answer.total_count))
    }

    async fn results_html(&self, params: &[(&str, String)], form: &[(&str, &str)], start: u32) -> Result<String> {
        let at = [("start", start.to_string()), ("count", PAGE.to_string()), ("cc", self.country.clone()), ("l", self.language.clone())];
        Ok(self.http.get("https://store.steampowered.com/search/results/").query(params).query(form).query(&at).send().await?.error_for_status()?.text().await?)
    }

    /// The results of `search` from place `start`, at most [`PAGE`], how many there are in all,
    /// and with the first ones what Steam says about all of them.
    pub async fn results(&self, search: &Search, start: u32) -> Result<(Vec<QueryItem>, u64, Option<Facts>)> {
        let (ids, total, facts) = if start == 0 {
            // The facts stand in the whole page only, and it has the rows too. Steam's
            // own page asks once as well: after some thirty requests in a few minutes
            // the server refuses the next ones.
            let page = self.results_html(&search.params(), &[], 0).await?;
            let ids = row_ids(&page);
            // Without the number the list ends with these rows.
            let total = count(&page).unwrap_or(ids.len() as u64);
            (ids, total, Some(facts(&page)))
        } else {
            let (ids, total) = self.results_page(&search.params(), start).await?;
            (ids, total, None)
        };
        let mut known = self.items(&ids).await?;
        // Keep Steam's order.
        known.sort_by_key(|item| ids.iter().position(|id| *id == item.app_id));
        Ok((known, total, facts))
    }

    /// The filters that Steam's search page has. It is a large page, so its answer is worth keeping.
    pub async fn search_groups(&self) -> Result<Vec<Group>> {
        let page = self.http.get("https://store.steampowered.com/search/").query(&[("cc", &self.country), ("l", &self.language)]);
        Ok(groups(&page.send().await?.error_for_status()?.text().await?))
    }
}

/// Read the filters off Steam's search page. Tags are not among them: their names come from elsewhere.
fn groups(page: &str) -> Vec<Group> {
    let mut out: Vec<Group> = Vec::new();
    for block in page.split("data-collapse-name=\"").skip(1) {
        let title = block.split_once("block_header").and_then(|(_, rest)| rest.split_once('>')?.1.split_once("class=\"block_content")).map(|(head, _)| html::text(head.rsplit_once('<').map_or(head, |h| h.0)));
        // Each value has a row and, in it, a button with the same marks.
        for row in block.split("<div class=\"tab_filter_control_row").skip(1) {
            let tag = row.split_once('>').map_or(row, |r| r.0);
            let attr = |name: &str| html::attr(tag, name).map(|v| html::decode(&v).trim().to_owned()).unwrap_or_default();
            let (param, value, words) = (attr("data-param"), attr("data-value"), attr("data-loc"));
            let Some(param) = PICKS.into_iter().find(|p| *p == param) else { continue };
            if value.is_empty() || words.is_empty() {
                continue;
            }
            match out.last_mut() {
                Some(group) if group.param == param => group.choices.push((value, words)),
                _ => out.push(Group { param, title: title.clone().unwrap_or_default(), choices: vec![(value, words)] }),
            }
        }
    }
    out
}

#[derive(serde::Deserialize)]
struct Answer {
    #[serde(default)]
    results_html: String,
    #[serde(default)]
    total_count: u64,
}

/// The apps of the rows, each once. A bundle names several ("10,20"): the first is its main app.
pub(crate) fn row_ids(page: &str) -> Vec<AppId> {
    let mut ids = Vec::new();
    for part in page.split("data-ds-appid=\"").skip(1) {
        if let Ok(id) = part.split(['"', ',']).next().unwrap_or_default().parse::<AppId>()
            && !ids.contains(&id)
        {
            ids.push(id);
        }
    }
    ids
}

/// The sentence over the rows without the names in it: "333 results match your
/// search. 12 titles (including <a>…</a>) have been excluded …". In every
/// language the first number is that of the results. The names of games in the
/// links can have numbers too.
fn sentence(page: &str) -> String {
    let line = page.split_once("id=\"search_results_filtered_warning\"").and_then(|(_, rest)| rest.split_once("<div>")?.1.split_once("</div>"));
    // Steam writes it elsewhere when nothing was found.
    let line = line.or_else(|| page.split_once("class=\"search_results_count\">")?.1.split_once("</div>")).map_or("", |line| line.0);
    let words: String = line.split("<a ").enumerate().map(|(i, part)| if i == 0 { part } else { part.split_once("</a>").map_or("", |p| p.1) }).collect();
    html::text(&words)
}

/// How many results a whole results page says there are.
fn count(page: &str) -> Option<u64> {
    numbers(&sentence(page)).first().copied()
}

/// Read [`Facts`] off a results page. What is not found stays empty.
fn facts(page: &str) -> Facts {
    let tags = page.split_once("PopulateTagFacetData(").and_then(|(_, rest)| serde_json::Deserializer::from_str(rest).into_iter::<Vec<(u32, String)>>().next()?.ok());
    let left_out = numbers(&sentence(page)).get(1).copied().unwrap_or(0);
    // The first list in the script is that of the Steam Deck.
    let deck = page.split_once("jsonCompatData = [").and_then(|(_, rest)| serde_json::Deserializer::from_str(&format!("[{rest}")).into_iter::<Vec<(u32, String)>>().next()?.ok());
    let known = |list: Option<Vec<(u32, String)>>| list.unwrap_or_default().into_iter().filter_map(|(id, n)| Some((id, n.parse().ok()?))).collect();
    Facts { tags: known(tags), left_out, deck: known(deck) }
}

/// The numbers in a sentence, "4,304" as one.
fn numbers(text: &str) -> Vec<u64> {
    text.split(|c: char| !c.is_ascii_digit() && !matches!(c, ',' | '.')).filter_map(|n| n.replace([',', '.'], "").parse().ok()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_filters_that_are_set_are_sent() {
        let search = Search { term: "hades".into(), ..Default::default() };
        assert_eq!(search.params(), [("term", "hades".to_owned())]);
        let mut search = Search { max_price: Some(1000), on_sale: true, tags: vec![19, 492], order: Order::PriceLow, ..search };
        search.pick("os", "win", true);
        search.pick("os", "linux", true);
        let sent: Vec<String> = search.params().into_iter().map(|(k, v)| format!("{k}={v}")).collect();
        assert_eq!(sent, ["term=hades", "maxprice=10", "specials=1", "tags=19,492", "os=win,linux", "sort_by=Price_ASC"]);
        let search = Search { maker: Some(("publisher".into(), "Valve".into())), max_price: Some(0), ..Default::default() };
        assert_eq!(search.params(), [("maxprice", "free".to_owned()), ("publisher", "Valve".to_owned())]);
        let search = Search { list: "popularnew", order: Order::Released, ..Default::default() };
        assert_eq!(search.params(), [("filter", "popularnew".to_owned()), ("sort_by", "Released_DESC".to_owned())]);
    }

    #[test]
    fn an_address_brings_back_every_filter() {
        let mut search = Search {
            term: "tom & co, 100%".into(),
            maker: Some(("franchise".into(), "Hades".into())),
            list: "comingsoon",
            max_price: Some(1500),
            on_sale: true,
            no_free: true,
            tags: vec![19],
            not_tags: vec![21, 597],
            order: Order::Reviews,
            adult: true,
            ..Default::default()
        };
        for (param, value) in [("supportedlang", "french"), ("supportedlang", "english"), ("category2", "22"), ("deck_compatibility", "3")] {
            search.pick(param, value, true);
        }
        assert_eq!(Search::from_params(search.params()), search);
        assert_eq!(Search::from_params(Vec::<(&str, &str)>::new()), Search::default());
        // What Aurora doesn't know, or can't read, changes nothing.
        assert_eq!(Search::from_params([("snr", "1_7"), ("page", "2"), ("filter", "new"), ("maxprice", "x"), ("maxprice", "99999999"), ("tags", "a,19")]), Search { tags: vec![19], ..Default::default() });
        // Both kinds of Spanish come together and go one by one.
        let mut spanish = Search::default();
        spanish.pick("supportedlang", "latam", true);
        assert!(spanish.is_picked("supportedlang", "spanish"));
        spanish.pick("supportedlang", "spanish", false);
        assert_eq!(spanish.picks, [("supportedlang", "latam".to_owned())]);
    }

    #[test]
    fn filters_are_read_off_the_search_page() {
        // Cut down from a real page.
        let page = r#"<div class="block search_collapse_block" data-collapse-name="price"><div role="button" class="block_header labs_block_header"><div>Affiner par prix</div></div>
                <div class="block_content block_content_inner"><div class="tab_filter_control_row " data-param="specials" data-value="__toggle" data-loc="Promotions" data-clientside="0"></div></div></div>
            <div class="block search_collapse_block" data-collapse-name="category2" data-collapse-default="true">
                <div data-panel="{&quot;focusable&quot;:true}" role="button" class="block_header labs_block_header">
                    <div>Affiner par fonctionnalités</div></div>
                <div class="block_content block_content_inner" id="narrow_category2">
                    <div class="tab_filter_control_row " data-param="category2" data-value="22" data-loc="Succès Steam" data-clientside="0"><span class="tab_filter_control" data-param="category2" data-value="22" data-loc="Succès Steam"></span></div>
                    <div class="tab_filter_control_row checked" data-param="category2" data-value="23" data-loc="Steam &amp; Cloud" data-clientside="0"></div></div></div>"#;
        let group = Group { param: "category2", title: "Affiner par fonctionnalités".into(), choices: vec![("22".into(), "Succès Steam".into()), ("23".into(), "Steam & Cloud".into())] };
        assert_eq!(groups(page), [group]);
        assert!(groups("another page").is_empty());
    }

    #[test]
    fn rows_name_each_app_once() {
        assert_eq!(row_ids(r#"<a data-ds-appid="10,20" ><a data-ds-appid="30"><a data-ds-appid="10"><a data-ds-bundleid="7">"#), [10, 30]);
        assert!(row_ids("").is_empty());
    }

    #[test]
    fn tags_and_games_left_out_are_read_off_the_page() {
        // Cut down from a real answer.
        let page = r#"<script>PopulateTagFacetData( [[4182,"206"],[492,"169"]], [], false );
                let jsonCompatData = null; jsonCompatData = [[0,"277"],[2,"29"],[3,"17"]]; PopulateHWCompatFacetData( jsonCompatData, [[2,"51"]], 0, 0 );</script>
            <div id="search_results_filtered_warning" class="collapsed" >
            <div>4,333 résultats correspondent à votre recherche. 12 titres (dont <a href="https://store.steampowered.com/app/7">Game 2</a>) ont été exclus.</div>
            <div class="settings_tab"> </div></div>"#;
        assert_eq!(facts(page), Facts { tags: vec![(4182, 206), (492, 169)], left_out: 12, deck: vec![(0, 277), (2, 29), (3, 17)] });
        assert_eq!(count(page), Some(4333));
        let page = r#"PopulateTagFacetData( [], [], false ); <div id="search_results_filtered_warning"><div>7 results match your search.</div></div>"#;
        assert_eq!((facts(page), count(page)), (Facts::default(), Some(7)));
        // Nothing was found.
        assert_eq!(count(r#"<div class="search_results_count">0 résultats correspondent à votre recherche.</div>"#), Some(0));
        assert_eq!((facts("another page"), count("another page")), (Facts::default(), None));
    }
}
