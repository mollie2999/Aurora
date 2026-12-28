//! What Steam's page of a game has beside [`crate::Details`]: early access,
//! press, awards, age ratings, links, notices and the Steam Deck come from
//! `GetItems`; other games, curators and the lines of the reviews are read off
//! the public page, the only place that has them. What is not found stays empty.

use crate::{Result, StoreClient, html};
use model::AppId;
use serde::Deserialize;
use serde_json::Value;

const APP_IMAGES: &str = "https://shared.akamai.steamstatic.com/store_item_assets/steam/apps";
const STORE: &str = "https://store.steampowered.com";

/// What a game has in one language. They stand in the order of [`crate::Details::languages`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
pub struct Support {
    /// Steam's number of the language: its place in [`model::STEAM_LANGUAGES`].
    #[serde(default = "unknown", rename = "elanguage")]
    pub language: i32,
    #[serde(default, rename = "supported")]
    pub interface: bool,
    #[serde(default, rename = "full_audio")]
    pub audio: bool,
    #[serde(default)]
    pub subtitles: bool,
}

fn unknown() -> i32 {
    -1
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Press {
    pub quote: String,
    pub score: String,
    pub site: String,
    pub url: String,
}

/// The class of a game at one of the age boards.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Rating {
    /// Steam's number of the board: 2 is PEGI.
    pub board: u32,
    pub class: String,
    pub reasons: Vec<String>,
    /// The sign of the board on Steam's server, and the site of the board.
    pub image: Option<String>,
    pub site: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Anticheat {
    /// Empty when its makers name none.
    pub name: String,
    pub kernel: bool,
}

/// The questions of early access in the order of Steam's page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Question {
    Why,
    HowLong,
    FullVersion,
    CurrentState,
    Pricing,
    Community,
}

/// `String`s called markup hold HTML with some BBCode in it.
#[derive(Debug, Clone, Default)]
pub struct Page {
    /// Steam's number for the kind of article: 0 a game, 4 an add-on, 6 software.
    pub kind: u32,
    pub languages: Vec<Support>,
    /// Steam's number for the kind of each social link, and its address.
    pub links: Vec<(u32, String)>,
    pub manual: Option<String>,
    pub stats: Option<String>,
    pub privacy: Option<String>,
    pub franchises: Vec<String>,
    /// When a game came into early access that has left it since (unix seconds), or 0.
    pub early_since: u64,
    /// It is in early access. The answers of its makers, as markup.
    pub early: Option<Vec<(Question, String)>>,
    pub press: Vec<Press>,
    /// The awards that its makers show, as markup.
    pub awards: String,
    pub rating: Option<Rating>,
    /// 1 purchases, 3 chat, 4 online play.
    pub interactive: Vec<u32>,
    /// 3 verified, 2 playable, 1 unsupported, 0 unknown.
    pub deck: u32,
    /// What came out of the test for that: how it is meant (4 good, 3 to know, 2 bad) and the end of Steam's name for it.
    pub deck_tests: Vec<(u32, String)>,
    /// The account of somebody else that is needed, and whether it can be linked to Steam's.
    pub account: Option<(String, bool)>,
    pub drm: Option<String>,
    /// Name and address of license agreements.
    pub agreements: Vec<(String, String)>,
    pub anticheat: Option<Anticheat>,
    /// Editions and the like that its makers tell of: title and markup.
    pub sections: Vec<(String, String)>,
    pub mature: String,
    pub generated: String,
    /// As markup.
    pub legal: String,
    pub metacritic: Option<String>,
    /// The packages of the add-ons on sale, and what they cost together.
    pub addons: Vec<u32>,
    pub addons_price: Option<String>,
    /// When it comes out (unix seconds), where Steam names the day.
    pub unlocks: Option<u64>,
}

/// A row of other games under the page.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Row {
    /// In the language of the page, as `more` is Steam's page with all of them.
    pub title: String,
    pub more: String,
    pub apps: Vec<AppId>,
}

/// What a game won at the Steam Awards of one year.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Award {
    pub year: u32,
    pub titles: Vec<String>,
    /// The trophy of that year.
    pub trophy: Option<String>,
}

/// A line about the reviews in the words of Steam's page.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Opinion {
    pub label: String,
    pub class: String,
    pub count: String,
    pub tip: String,
    /// One of Steam's scores for the same class: 9 good, 5 mixed, 1 bad, 0 none or too few reviews.
    pub score: u32,
}

/// What only the public page has.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Around {
    pub opinions: Vec<Opinion>,
    /// Other games of its makers.
    pub makers: Vec<Row>,
    pub similar: Option<Row>,
    /// How many curators wrote about the game.
    pub curators: u64,
    pub awards: Vec<Award>,
    /// Up to four items of the game in the Points Shop, name and picture, and how many there are.
    pub rewards: Vec<(String, String)>,
    pub rewards_total: u64,
    /// The anti-cheat stays on the computer when the game goes.
    pub anticheat_stays: bool,
    /// The add-on that stands first, with a picture, and the word that says why. That can be empty.
    pub addon: Option<(AppId, String)>,
}

impl StoreClient {
    /// What `GetItems` knows of the page of `id`.
    pub async fn page(&self, id: AppId) -> Result<Page> {
        let data = serde_json::json!({
            "include_basic_info": true, "include_release": true, "include_platforms": true, "include_ratings": true,
            "include_supported_languages": true, "include_links": true, "include_extra_details": true,
        });
        let found: Vec<RawPage> = self.get_items(serde_json::json!([{ "appid": id }]), data).await?;
        Ok(found.into_iter().next().map(|raw| raw.read(id)).unwrap_or_default())
    }

    /// The games that are played most on Steam Decks this year. Steam's pages say
    /// so of the first ones: the 73rd has the banner, the 76th has not.
    pub async fn deck_favorites(&self) -> Result<Vec<AppId>> {
        #[derive(Deserialize)]
        struct Answer {
            response: Ranks,
        }
        #[derive(Deserialize)]
        struct Ranks {
            #[serde(default)]
            ranks: Vec<Rank>,
        }
        #[derive(Deserialize)]
        struct Rank {
            appid: AppId,
        }
        let input = serde_json::json!({ "top_played_period": 3, "count": 75, "context": { "language": self.language, "country_code": self.country.to_uppercase() } });
        let request = self.http.get("https://api.steampowered.com/ISteamChartsService/GetMostPlayedSteamDeckGames/v1/").query(&[("input_json", input.to_string())]);
        let answer: Answer = self.cached_json(request, std::time::Duration::from_secs(24 * 60 * 60)).await?;
        Ok(answer.response.ranks.into_iter().map(|r| r.appid).collect())
    }

    /// What the public page of `id` has around the game. Whoever comes here has
    /// passed the question about mature content already, so Steam's own is answered.
    pub async fn around(&self, id: AppId) -> Result<Around> {
        let request = self.http.get(format!("{STORE}/app/{id}/")).query(&[("cc", &self.country), ("l", &self.language)]);
        let page = request.header("Cookie", "birthtime=0; lastagecheckage=1-0-1990; wants_mature_content=1").send().await?.error_for_status()?.text().await?;
        Ok(around(&page))
    }
}

fn around(page: &str) -> Around {
    // The first element of the page with this mark, its text up to `end`.
    let between = |text: &str, start: &str, end: &str| -> Option<String> {
        let rest = text.split_once(start)?.1;
        Some(html::text(rest.split_once('>')?.1.split_once(end)?.0))
    };
    let rows = |kind: &str| -> Vec<Row> {
        page.split(&format!("data-featuretarget=\"{kind}\" data-props=\"")).skip(1).filter_map(|rest| {
            let raw: RawRow = serde_json::from_str(&html::decode(rest.split_once('"')?.0)).ok()?;
            let more = html::valid_http_url(raw.see_all.split("?snr=").next().unwrap_or_default()).unwrap_or_default();
            Some(Row { title: raw.title, more, apps: raw.apps })
        }).filter(|row| !row.apps.is_empty()).collect()
    };
    // The same lines stand on the page again for small screens, with an id of their own.
    let opinions = page.split("<a class=\"user_reviews_summary_row\"").skip(1).filter_map(|rest| {
        let row = rest.split_once("</a>")?.0;
        let tip = row.split_once("data-tooltip-html=\"").and_then(|(_, r)| r.split_once('"')).map(|r| html::text(r.0)).unwrap_or_default();
        // Bad ones have no name of their own.
        let score = row.split_once("game_review_summary ").map_or(0, |(_, r)| match r.split('"').next() {
            Some("positive") => 9,
            Some("mixed") => 5,
            Some("not_enough_reviews" | "no_reviews") => 0,
            _ => 1,
        });
        let count = between(row, "responsive_hidden\"", "</span>").unwrap_or_default();
        // A game that nobody reviewed has plain words there.
        let class = between(row, "game_review_summary", "</span>").or_else(|| between(row, "class=\"summary column", "</div>"))?;
        Some(Opinion { label: between(row, "class=\"subtitle", "</div>")?, class, count: count.trim_matches(['(', ')', ' ']).to_owned(), tip, score })
    });
    let awards = page.split("<a class=\"steamawards").skip(1).filter_map(|rest| {
        let (year, rest) = rest.split_once("</a>")?.0.split_once("_app_square_ctn")?;
        let titles = rest.split("award_title").skip(1).filter_map(|t| between(t, "", "</div>")).filter(|t| !t.is_empty()).collect::<Vec<_>>();
        let trophy = html::attr(rest.split_once("<img ")?.1, "src").and_then(|src| html::valid_http_url(&html::decode(&src)));
        Some(Award { year: year.parse().ok()?, titles, trophy })
    });
    let number = |text: Option<String>| text.unwrap_or_default().chars().filter(char::is_ascii_digit).collect::<String>().parse().unwrap_or(0);
    let rewards: Vec<(String, String)> = page.split("class=\"communitylink_points_shop_item\"").skip(1).filter_map(|rest| {
        let picture = rest.split_once("</a>")?.0.split_once("<img ")?.1;
        let attr = |name: &str| html::attr(picture, name).map(|v| html::decode(&v).into_owned());
        Some((attr("title").unwrap_or_default(), html::valid_http_url(&attr("src")?)?))
    }).collect();
    Around {
        opinions: opinions.collect(),
        makers: rows("creatorhome-carousel"),
        similar: rows("storeitems-carousel").pop(),
        curators: number(between(page, "class=\"no_curators_followed\"", "<a ")),
        awards: awards.filter(|a| !a.titles.is_empty()).collect(),
        // The tile behind the four says how many there are.
        rewards_total: number(between(page, "communitylink_points_shop_item communitylink_achivement_plusmore", "</a>")).max(rewards.len() as u64),
        rewards,
        anticheat_stays: page.contains("class=\"anticheat_uninstalls\""),
        addon: page.split_once("game_area_dlc_row dlc_highlight").and_then(|(_, rest)| {
            let row = rest.split_once("id=\"dlc_row_")?.1.split_once("</a>")?.0;
            Some((row.split_once('"')?.0.parse().ok()?, between(row, "class=\"dlc_highlight_reason\"", "</div>").unwrap_or_default()))
        }),
    }
}

/// Steam's BBCode as HTML where the two differ in what they hold: the pictures
/// and films of the page of `id`, and the ends of lines.
fn markup(src: &str, id: AppId) -> String {
    let src = src.replace("{STEAM_APP_IMAGE}", &format!("{APP_IMAGES}/{id}")).replace("\r\n", "\n");
    let mut out = String::new();
    let mut rest = src.as_str();
    while let Some((before, tag)) = rest.split_once("[img ") {
        let Some((tag, after)) = tag.split_once(']') else { break };
        out.push_str(before);
        let attr = |name: &str| html::attr(tag, name).unwrap_or_default();
        let size = format!("width=\"{}\" height=\"{}\"", attr("width"), attr("height"));
        let (webm, mp4) = (attr("webm"), attr("mp4"));
        if webm.is_empty() && mp4.is_empty() {
            out.push_str(&format!("<img src=\"{}\" {size}>", attr("src")));
        } else {
            out.push_str(&format!("<video poster=\"{}\" {size}><source src=\"{webm}\"><source src=\"{mp4}\"></video>", attr("poster")));
        }
        rest = after.strip_prefix("[/img]").unwrap_or(after);
    }
    out.push_str(rest);
    while let Some(at) = out.find("[p]").or_else(|| out.find("[p ")) {
        let Some(end) = out[at..].find(']') else { break };
        out.replace_range(at..=at + end, "<p>");
    }
    out = out.replace("[/p]", "</p>");
    // The end of a line behind a block is no line of its own.
    for end in ["[/h1]", "[/h2]", "[/h3]", "</p>", "[/list]", "[/olist]", "[/quote]"] {
        out = out.replace(&format!("{end}\n"), end);
    }
    out.replace("\n[*]", "[*]").replace('\n', "<br>")
}

#[derive(Deserialize)]
struct RawRow {
    #[serde(default)]
    title: String,
    #[serde(default, rename = "seeAllLink")]
    see_all: String,
    #[serde(default, rename = "appIDs")]
    apps: Vec<AppId>,
}

/// Read piece by piece: one that Steam changes leaves the others.
#[derive(Deserialize)]
struct RawPage {
    #[serde(default, rename = "type")]
    kind: u32,
    #[serde(default)]
    basic_info: Value,
    #[serde(default)]
    release: Value,
    #[serde(default)]
    platforms: Value,
    #[serde(default)]
    game_rating: Value,
    #[serde(default)]
    supported_languages: Vec<Support>,
    #[serde(default)]
    links: Value,
    #[serde(default)]
    is_early_access: bool,
    #[serde(default)]
    extra_details: Value,
}

impl RawPage {
    fn read(self, id: AppId) -> Page {
        let extra = &self.extra_details;
        let text = |v: &Value| v.as_str().map(|s| s.trim().to_owned()).unwrap_or_default();
        let some = |v: &Value| Some(text(v)).filter(|s| !s.is_empty());
        let web = |v: &Value| html::valid_http_url(v.as_str()?);
        let number = |v: &Value| v.as_u64().unwrap_or(0) as u32;
        let list = |v: &Value| v.as_array().cloned().unwrap_or_default();
        let marked = |v: &Value| markup(&text(v), id);
        let info = &extra["links_and_info"];
        let coming = self.release["is_coming_soon"].as_bool() == Some(true);
        let released = self.release["steam_release_date"].as_u64().unwrap_or(0);
        let first = self.release["original_steam_release_date"].as_u64().unwrap_or(0);
        let early = &extra["early_access"];
        use Question::*;
        let questions = [(Why, "why_bbcode"), (HowLong, "how_long_bbcode"), (FullVersion, "full_version_bbcode"), (CurrentState, "current_state_bbcode"), (Pricing, "pricing_bbcode"), (Community, "community_bbcode")];
        let rating = &self.game_rating;
        let anticheat = &extra["anticheat"];
        let dlc = &extra["dlc_for_purchase"];
        let mut addons: Vec<u32> = Vec::new();
        for package in list(&dlc["dlc"]).iter().map(|d| number(&d["packageid"])).filter(|p| *p != 0) {
            if !addons.contains(&package) {
                addons.push(package);
            }
        }
        Page {
            kind: self.kind,
            languages: self.supported_languages,
            links: list(&self.links).iter().filter_map(|l| Some((number(&l["link_type"]), web(&l["url"])?))).collect(),
            manual: web(&info["online_manual_url"]),
            stats: web(&info["stats_url"]),
            privacy: web(&info["privacy_policy_url"]),
            franchises: list(&self.basic_info["franchises"]).iter().filter_map(|f| some(&f["name"])).collect(),
            early_since: if first > 0 && first < released && !self.is_early_access && early.is_object() { first } else { 0 },
            early: self.is_early_access.then(|| questions.into_iter().filter_map(|(q, key)| some(&early[key]).map(|t| (q, markup(&t, id)))).collect()),
            press: list(&extra["press_review"]).into_iter().filter_map(|p| serde_json::from_value(p).ok()).collect(),
            awards: marked(&extra["partner_awards_bbcode"]),
            rating: some(&rating["rating"]).map(|class| Rating {
                board: number(&rating["agency"]),
                class,
                reasons: list(&rating["descriptors"]).iter().filter_map(some).collect(),
                image: rating["image_url"].as_str().and_then(|path| html::valid_http_url(&format!("https://store.akamai.steamstatic.com/{path}"))),
                site: web(&rating["image_target"]),
            }),
            interactive: list(&extra["interactive_elements"]).iter().map(number).collect(),
            deck: number(&self.platforms["steam_deck_compat_category"]),
            deck_tests: list(&extra["hardware_compatibility"]["steam_deck_tests"])
                .iter()
                .filter_map(|t| Some((number(&t["display_type"]), t["loc_token"].as_str()?.strip_prefix("#SteamDeckVerified_TestResult_")?.to_owned())))
                .collect(),
            account: some(&extra["user_account_third_party"]).map(|name| (name, extra["user_account_third_party_link_to_steam"].as_bool() == Some(true))),
            drm: some(&extra["drm_third_party_type"]),
            agreements: list(&extra["eula"]).iter().filter_map(|e| Some((some(&e["name"])?, web(&e["url"])?))).collect(),
            anticheat: some(&anticheat["name"]).map(|name| Anticheat { name, kernel: anticheat["kernel_mode"].as_bool() == Some(true) }),
            sections: list(&extra["section"]).iter().filter_map(|s| Some((some(&s["label"])?, marked(&s["content_bbcode"])))).filter(|s| !s.1.is_empty()).collect(),
            mature: text(&extra["content_survey_notes"]),
            generated: text(&extra["content_survey_ai_notes"]),
            legal: marked(&extra["legal_notice_bbcode"]),
            metacritic: web(&extra["metacritic"]["url"]),
            addons,
            addons_price: some(&dlc["formatted_total_price"]),
            unlocks: (coming && released > 0 && self.release["coming_soon_display"] == "date_full").then_some(released),
        }
    }
}

/// A time that is left, in the unit of Steam's pages: the largest one of which
/// at least two are left, cut to a whole number.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Left {
    Months(u64),
    Weeks(u64),
    Days(u64),
    Hours(u64),
    Minutes(u64),
}

impl Left {
    pub fn of(seconds: u64) -> Self {
        // A twelfth of a year. Steam changed from "8 weeks" to "2 months" between 60.7 and 61.3 days.
        const MONTH: u64 = 2_629_800;
        const DAY: u64 = 86_400;
        match seconds {
            s if s >= 2 * MONTH => Left::Months(s / MONTH),
            s if s >= 14 * DAY => Left::Weeks(s / (7 * DAY)),
            s if s >= 2 * DAY => Left::Days(s / DAY),
            s if s >= 2 * 3600 => Left::Hours(s / 3600),
            s => Left::Minutes((s / 60).max(1)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_time_left_is_cut_as_on_steams_pages() {
        // Seconds until a release and what Steam's page wrote, on 27 December 2026.
        let seen = [
            (56_217, Left::Hours(15)), (63_417, Left::Hours(17)), (196_571, Left::Days(2)), (355_017, Left::Days(4)), (369_957, Left::Days(4)),
            (1_625_817, Left::Weeks(2)), (3_393_417, Left::Weeks(5)), (5_248_028, Left::Weeks(8)), (5_295_547, Left::Months(2)), (7_050_983, Left::Months(2)),
        ];
        for (seconds, left) in seen {
            assert_eq!(Left::of(seconds), left, "{seconds}");
        }
        assert_eq!([Left::of(3600), Left::of(0)], [Left::Minutes(60), Left::Minutes(1)]);
    }

    #[test]
    fn an_answer_about_a_page_is_read_piece_by_piece() {
        // Cut down from real answers for several games.
        let json = r##"{"appid":1,"type":6,"basic_info":{"franchises":[{"name":"Hades"}]},"release":{"steam_release_date":1758816089,"original_steam_release_date":1715014173},
            "platforms":{"steam_deck_compat_category":3},"links":[{"link_type":3,"url":"https://x.com/a"},{"link_type":1,"url":"javascript:b"}],
            "supported_languages":[{"elanguage":0,"supported":true,"full_audio":true,"subtitles":true},{"elanguage":2,"supported":true,"full_audio":false,"subtitles":true}],
            "game_rating":{"rating":"16","descriptors":["Violence"],"agency":2,"image_url":"public/shared/images/game_ratings/PEGI/16.png","image_target":"https://www.pegi.info/"},
            "extra_details":{"eula":[{"name":"EULA","url":"https://store.steampowered.com//eula/1"}],
                "early_access":{"why_bbcode":"[b]Why[/b]"},"anticheat":{"kernel_mode":true,"name":"BattlEye"},"interactive_elements":[1,3],
                "press_review":[{"quote":"Good. ","score":"10/10","site":"IGN","url":"https://ign.com/"}],"user_account_third_party":"Account",
                "section":[{"label":"Deluxe","content_bbcode":"[p align=\"start\"][img src=\"{STEAM_APP_IMAGE}/extras/a.webp\" poster=\"{STEAM_APP_IMAGE}/extras/a.avif\" width=\"600\" height=\"300\" webm=\"{STEAM_APP_IMAGE}/extras/a.webm\"][/img][/p]\nText\r\nmore"}],
                "hardware_compatibility":{"steam_deck_tests":[{"display_type":3,"loc_token":"#SteamDeckVerified_TestResult_InterfaceTextIsNotLegible"},{"display_type":4,"loc_token":"#Other"}]},
                "dlc_for_purchase":{"dlc":[{"appid":2,"packageid":20,"highlight_reason":1},{"appid":3},{"appid":2,"packageid":20}],"formatted_total_price":"5,85€"},
                "links_and_info":{"stats_url":"https://a.example/stats"}}}"##;
        let page = serde_json::from_str::<RawPage>(json).unwrap().read(1);
        assert_eq!(page.languages, [Support { language: 0, interface: true, audio: true, subtitles: true }, Support { language: 2, interface: true, audio: false, subtitles: true }]);
        assert_eq!((page.kind, page.links.len(), page.links[0].0, page.deck, page.early_since, page.early), (6, 1, 3, 3, 1715014173, None));
        assert_eq!(page.franchises, ["Hades"]);
        let rating = page.rating.unwrap();
        assert_eq!((rating.board, rating.class.as_str(), rating.image.as_deref()), (2, "16", Some("https://store.akamai.steamstatic.com/public/shared/images/game_ratings/PEGI/16.png")));
        assert_eq!((page.anticheat, page.account), (Some(Anticheat { name: "BattlEye".into(), kernel: true }), Some(("Account".to_owned(), false))));
        assert_eq!(page.deck_tests, [(3, "InterfaceTextIsNotLegible".to_owned())]);
        assert_eq!((page.addons, page.addons_price.as_deref(), page.stats.as_deref(), page.manual, page.unlocks), (vec![20], Some("5,85€"), Some("https://a.example/stats"), None, None));
        let files = format!("{APP_IMAGES}/1/extras/a");
        assert_eq!(page.sections[0].1, format!("<p><video poster=\"{files}.avif\" width=\"600\" height=\"300\"><source src=\"{files}.webm\"><source src=\"\"></video></p>Text<br>more"));

        // One in early access that is not out yet.
        let json = r#"{"is_early_access":true,"release":{"steam_release_date":1799989200,"is_coming_soon":true,"coming_soon_display":"date_full"},"extra_details":{"early_access":{"why_bbcode":"Why","pricing_bbcode":""}}}"#;
        let page = serde_json::from_str::<RawPage>(json).unwrap().read(1);
        assert_eq!((page.early, page.unlocks, page.early_since), (Some(vec![(Question::Why, "Why".to_owned())]), Some(1799989200), 0));
        // Nothing at all.
        let page = serde_json::from_str::<RawPage>("{}").unwrap().read(1);
        assert!(page.early.is_none() && page.rating.is_none() && page.legal.is_empty() && page.anticheat.is_none());
    }

    #[test]
    fn other_games_and_reviews_are_read_off_the_page() {
        // Cut down from a real page.
        let page = r##"<a class="user_reviews_summary_row" href="#app_reviews_hash" data-tooltip-html="94 % des 1,081 &eacute;">
                <div class="subtitle column">Évaluations récentes :</div>
                <div class="summary column"><span class="game_review_summary positive">très positives</span> <span class="responsive_hidden"> (1 081) </span></div></a>
            <a class="user_reviews_summary_row" href="#"><div class="subtitle column all">Évaluations en Français :</div><span class="game_review_summary mixed" itemprop="description">moyennes</span></a>
            <a id="appReviewsAll_responsive" class="user_reviews_summary_row"><div class="subtitle column all">Again</div><span class="game_review_summary positive">x</span></a>
            <div data-featuretarget="creatorhome-carousel" data-props="{&quot;title&quot;:&quot;Supergiant Games : autres jeux&quot;,&quot;clanID&quot;:3584665,&quot;seeAllLink&quot;:&quot;https://store.steampowered.com/franchise/supergiantgames?snr=1_5_9__317&quot;,&quot;appIDs&quot;:[1145360,2950840]}"></div>
            <div data-featuretarget="storeitems-carousel" data-props="{&quot;title&quot;:&quot;Plus comme Tom &amp;amp; Co&quot;,&quot;seeAllLink&quot;:&quot;https://store.steampowered.com/recommended/morelike/app/1145350/?snr=1_5_9__300&quot;,&quot;appIDs&quot;:[2322010]}"></div>
            <a class="steamawards2022_app_square_ctn" href="https://store.steampowered.com/steamawards/2022"><div class="steamawards_app_banner_awardstitle">Les Steam Awards&nbsp;</div>
                <div class="steamawards2022_app_banner_header award_title small">Jeu de l'année <span> </span></div><div class="steamawards2022_app_banner_header award_title small">Nullité</div>
                <img src="https://cdn.akamai.steamstatic.com/trophy_2022.png?v=3" alt=""></a>
            <a class="communitylink_points_shop_item" href="https://store.steampowered.com/points/shop/app/1145350/reward/430402/">
                <img class="" title="Hades &amp; II" src="https://shared.akamai.steamstatic.com/community_assets/images/items/1145350/a.avif"></a>
            <a class="communitylink_points_shop_item communitylink_achivement_plusmore" href="https://store.steampowered.com/points/shop/app/1145350/">
                Tout afficher (1,039) </a>
            <div class="no_curators_followed">
                1,852 groupes de curation ont évalué ce produit. Cliquez <a href="https://store.steampowered.com/curators/">ici</a> pour les voir. </div>
            <a class="game_area_dlc_row dlc_highlight odd ds_collapse_flag" id="dlc_row_4898900"
                href="https://store.steampowered.com/app/4898900/"><div class="dlc_highlight_reason_container"><div class="dlc_highlight_reason">Nouveauté</div></div></a><a class="game_area_dlc_row  even" id="dlc_row_4091290"></a>"##;
        let found = around(page);
        assert_eq!(found.opinions.len(), 2);
        assert_eq!((found.opinions[0].label.as_str(), found.opinions[0].class.as_str(), found.opinions[0].count.as_str(), found.opinions[0].score), ("Évaluations récentes :", "très positives", "1 081", 9));
        assert_eq!((found.opinions[1].class.as_str(), found.opinions[1].count.as_str(), found.opinions[1].score), ("moyennes", "", 5));
        assert_eq!((found.rewards.as_slice(), found.rewards_total), (&[("Hades & II".to_owned(), "https://shared.akamai.steamstatic.com/community_assets/images/items/1145350/a.avif".to_owned())][..], 1039));
        assert_eq!(found.makers, [Row { title: "Supergiant Games : autres jeux".into(), more: "https://store.steampowered.com/franchise/supergiantgames".into(), apps: vec![1145360, 2950840] }]);
        let similar = found.similar.unwrap();
        assert_eq!((similar.more.as_str(), similar.apps, found.curators, found.anticheat_stays), ("https://store.steampowered.com/recommended/morelike/app/1145350/", vec![2322010], 1852, false));
        let award = Award { year: 2022, titles: vec!["Jeu de l'année".into(), "Nullité".into()], trophy: Some("https://cdn.akamai.steamstatic.com/trophy_2022.png?v=3".into()) };
        assert_eq!((found.awards.as_slice(), found.addon), (&[award][..], Some((4898900, "Nouveauté".to_owned()))));
        assert_eq!(around("another page"), Around::default());
    }

    #[test]
    fn a_game_with_bad_reviews_few_or_none_has_a_line_too() {
        // Cut down from three real pages.
        let bad = r##"<a class="user_reviews_summary_row" href="#app_reviews_hash" data-tooltip-html="34 % des 41 évaluations."><div class="subtitle column all"> Toutes les éval. : </div>
            <div class="summary column"> <span class="game_review_summary " itemprop="description">plutôt négatives</span></div></a>"##;
        let few = r##"<a class="user_reviews_summary_row" href="#app_reviews_hash" data-tooltip-html="Davantage d'évaluations sont nécessaires."><div class="subtitle column all"> Toutes les éval. : </div>
            <div class="summary column"> <span class="game_review_summary not_enough_reviews" itemprop="description">5 évaluations</span><span class="nonresponsive_hidden responsive_reviewdesc"> - Davantage</span></div></a>"##;
        let none = r##"<a class="user_reviews_summary_row" href="#app_reviews_hash" data-tooltip-html="aucune évaluation"><div class="subtitle column all"> Toutes les éval. : </div>
            <div class="summary column"> aucune évaluation </div></a>"##;
        for (page, words, score) in [(bad, "plutôt négatives", 1), (few, "5 évaluations", 0), (none, "aucune évaluation", 0)] {
            let line = around(page).opinions.pop().expect(words);
            assert_eq!((line.label.as_str(), line.class.as_str(), line.count.as_str(), line.score), ("Toutes les éval. :", words, "", score));
        }
    }
}
