//! Steam groups: the page of one, its announcements, its members and what
//! people wrote about it. Everything here only reads.

use super::{BASE_ID, COMMUNITY, Topic, between, decode, element, strip_tags, topics_in};
use crate::community_actions::{NO_GROUP, is_clan};
use crate::market::{Web, page, validate_steam_url};
use model::{AppId, SteamId};
use serde_json::Value;
use store::events::EventKind;

/// How many announcements are asked for at a time.
pub const POSTS: u32 = 10;

/// How somebody who is not in a group gets into it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Join {
    /// The page does not say: it has no such button for members.
    #[default]
    Unknown,
    /// By a button with these words. They tell an open group from one that asks
    /// its officers, in the language the page was asked in.
    Button(String),
    InviteOnly,
}

/// A group's page: what it is, who is around, what is new.
#[derive(Debug, Clone, Default)]
pub struct Group {
    pub id: SteamId,
    pub name: String,
    pub abbreviation: String,
    /// Its name in addresses (steamcommunity.com/groups/NAME).
    pub url: String,
    pub headline: String,
    /// Steam's HTML.
    pub summary: String,
    pub avatar: String,
    pub members: u32,
    pub in_game: u32,
    pub online: u32,
    pub in_chat: u32,
    /// The first members Steam lists, up to 1000.
    pub member_ids: Vec<SteamId>,
    pub join: Join,
    /// When it was founded, its language, its country: a label and its value.
    pub facts: Vec<(String, String)>,
    /// The games it is about: id, name, icon.
    pub games: Vec<(AppId, String, String)>,
    /// Pictures of members for the head of the page.
    pub faces: Vec<String>,
    /// Some members, each part with its title ("Administrators").
    pub people: Vec<(String, Vec<Member>)>,
    /// The discussions with new answers.
    pub topics: Vec<Topic>,
    /// The newest announcements, and how many there are.
    pub news: Vec<Announced>,
    pub news_total: u32,
    /// The account may write a comment.
    pub may_comment: bool,
}

/// An announcement as the front of a group shows it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Announced {
    pub title: String,
    pub url: String,
    /// "23 December - mikela | 18 Comments", in the language of the page.
    pub about: String,
    /// Steam's HTML.
    pub html: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Presence {
    #[default]
    Offline,
    Online,
    InGame,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rank {
    Officer,
    Moderator,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Member {
    pub id: SteamId,
    pub name: String,
    pub avatar: String,
    pub presence: Presence,
    /// With Steam's word for it, which also tells the owner from an officer.
    pub rank: Option<(Rank, String)>,
    /// What stands under the name: "Online", "In-Game" and the game.
    pub lines: Vec<String>,
}

/// A page of the members.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Members {
    pub list: Vec<Member>,
    /// "1 - 43 of 493,041 Members", in the language of the page.
    pub shown: String,
    pub pages: u32,
}

/// An announcement or an event with all its text.
#[derive(Debug, Clone)]
pub struct GroupPost {
    pub title: String,
    pub kind: EventKind,
    pub time: u64,
    /// BBCode.
    pub body: String,
    pub url: String,
    /// The discussion with its comments.
    pub talk: Option<String>,
    pub likes: u32,
    pub comments: u32,
}

/// What a group has planned in a month, and what is over.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Events {
    /// The name of the month, in the language of the page.
    pub month: String,
    pub coming: Vec<EventLine>,
    pub past: Vec<EventLine>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EventLine {
    pub id: u64,
    pub title: String,
    pub url: String,
    /// Unix time.
    pub time: u64,
    /// "3 comments...", in the language of the page.
    pub about: String,
}

/// Where the pages of a group are: `gid/ID` or `groups/NAME`. A name can have
/// nothing but digits too, so only the full id of a group is taken for one.
pub fn group_path(key: &str) -> Option<String> {
    let fits = !key.is_empty() && key.len() <= 64 && key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
    let kind = if key.parse().is_ok_and(is_clan) { "gid" } else { "groups" };
    fits.then(|| format!("{kind}/{key}"))
}

/// A page of a group with its query.
fn address(key: &str, tail: &str, query: &[(&str, &str)]) -> Result<String, String> {
    let path = group_path(key).ok_or(NO_GROUP)?;
    let mut url = validate_steam_url(&format!("{COMMUNITY}/{path}{tail}"), "steamcommunity.com").map_err(|_| NO_GROUP.to_string())?;
    url.query_pairs_mut().extend_pairs(query);
    Ok(url.into())
}

pub(super) async fn group(web: &Web, key: &str, language: &str) -> Result<Group, String> {
    let (list, front, talk) = (address(key, "/memberslistxml/", &[("xml", "1"), ("p", "1")])?, address(key, "", &[("l", language)])?, address(key, "/trendingtopics", &[("l", language)])?);
    let (list, front, talk) = tokio::join!(page(web, &list), page(web, &front), page(web, &talk));
    let mut group = parse_group(&list?)?;
    // The rest is more than nothing without these two.
    if let Ok(html) = front {
        parse_front(&html, &mut group);
    }
    group.topics = talk.map(|html| topics_in(&html)).unwrap_or_default();
    Ok(group)
}

fn xml_field(s: &str, tag: &str) -> String {
    let raw = between(s, &format!("<{tag}>"), &format!("</{tag}>")).unwrap_or_default().trim();
    raw.strip_prefix("<![CDATA[").and_then(|r| r.strip_suffix("]]>")).unwrap_or(raw).trim().to_string()
}

/// The details of a group and its first members, from its `memberslistxml`.
pub fn parse_group(xml: &str) -> Result<Group, String> {
    let Some(details) = between(xml, "<groupDetails>", "</groupDetails>") else {
        return Err("Steam didn't send this group. It may be private or gone.".into());
    };
    let id = xml_field(xml, "groupID64").parse().ok().filter(|id| is_clan(*id)).ok_or(NO_GROUP)?;
    let count = |tag: &str| xml_field(details, tag).replace(',', "").parse().unwrap_or(0);
    let members = between(xml, "<members>", "</members>").unwrap_or_default();
    Ok(Group {
        id,
        name: decode(&xml_field(details, "groupName")),
        url: xml_field(details, "groupURL"),
        headline: decode(&xml_field(details, "headline")),
        summary: xml_field(details, "summary"),
        avatar: xml_field(details, "avatarFull"),
        members: count("memberCount"),
        in_game: count("membersInGame"),
        online: count("membersOnline"),
        in_chat: count("membersInChat"),
        member_ids: members.split("<steamID64>").skip(1).filter_map(|m| m.split('<').next()?.trim().parse().ok()).collect(),
        ..Default::default()
    })
}

/// The number in "(1,500)".
fn in_brackets(text: &str) -> u32 {
    text.rsplit_once('(').map(|(_, n)| n.chars().filter(char::is_ascii_digit).collect::<String>()).and_then(|n| n.parse().ok()).unwrap_or(0)
}

/// What only the page of a group says.
fn parse_front(html: &str, group: &mut Group) {
    group.abbreviation = element(html, "<span class=\"grouppage_header_abbrev\"").map(strip_tags).unwrap_or_default();
    group.join = match element(html, "<div class=\"grouppage_join_area") {
        Some(area) if area.contains("icon_inviteonly") => Join::InviteOnly,
        Some(area) if area.contains("join_group_form") => Join::Button(strip_tags(area)),
        _ => Join::Unknown,
    };
    group.faces = html.split("class=\"member_tile\"").skip(1).filter_map(|tile| super::valid_http_url(between(tile, "data-delayed-image=\"", "\"")?)).collect();
    // The page says all this twice: once for phones, over the right column.
    let side = html.rfind("class=\"rightcol").map_or("", |at| &html[at..]);
    let text = |block: &str, class: &str| element(block, &format!("<div class=\"{class}\"")).map(strip_tags).unwrap_or_default();
    group.facts = side.split("class=\"groupstat").skip(1).map(|fact| (text(fact, "label"), text(fact, "data"))).filter(|(label, value)| !label.is_empty() && !value.is_empty()).collect();
    group.games = side
        .split("class=\"group_associated_game ")
        .skip(1)
        .filter_map(|game| {
            let app = between(game, "/app/", "\"")?.parse().ok()?;
            let name = between(&game[game.find("class=\"hoverunderline\"")?..], ">", "</a>").map(strip_tags)?;
            Some((app, name, between(game, "<img src=\"", "\"").and_then(super::valid_http_url).unwrap_or_default()))
        })
        .collect();
    group.people = element(html, "<div class=\"membergrid\"")
        .unwrap_or_default()
        .split("<div class=\"member_sectionheader\"")
        .skip(1)
        .map(|part| {
            let title = part.split_once("</div>").map_or("", |(title, _)| title.trim_start_matches('>'));
            (strip_tags(title), part.split("class=\"playerAvatar ").skip(1).filter_map(person).collect())
        })
        .filter(|(_, list): &(String, Vec<Member>)| !list.is_empty())
        .collect();
    let news = element(html, "<div class=\"group_content group_announcements\"").unwrap_or_default();
    group.news_total = in_brackets(&text(news, "group_content_header_viewmore"));
    group.news = news.split("class=\"group_overview_announcement ").skip(1).filter_map(announced).collect();
    group.may_comment = html.contains(&format!("commentthread_Clan_{}_textarea", group.id));
}

/// Somebody whose picture begins after its class, `in-game">…`.
fn person(block: &str) -> Option<Member> {
    let account: u64 = between(block, "data-miniprofile=\"", "\"")?.parse().ok()?;
    Some(Member { id: account + BASE_ID, presence: presence(block), avatar: between(block, "<img src=\"", "\"").and_then(super::valid_http_url).unwrap_or_default(), ..Default::default() })
}

fn presence(class: &str) -> Presence {
    match class.split('"').next().unwrap_or_default().trim() {
        "online" => Presence::Online,
        "in-game" => Presence::InGame,
        _ => Presence::Offline,
    }
}

fn announced(block: &str) -> Option<Announced> {
    let link = &block[block.find("class=\"large_title\"")?..];
    let url = between(link, "href=\"", "\"").filter(|url| validate_steam_url(url, "steamcommunity.com").is_ok())?;
    let html = between(block, "<p class=\"group_body_links\">", "<div class=\"group_overview_announcement_readmore\"").unwrap_or_default().trim();
    Some(Announced {
        title: strip_tags(between(link, ">", "</a>")?),
        url: url.to_string(),
        about: element(block, "<div class=\"group_overview_announcement_footer\"").map(strip_tags).unwrap_or_default(),
        html: html.rsplit_once("</p>").map_or(html, |(html, _)| html).trim().to_string(),
    })
}

pub(super) async fn members(web: &Web, key: &str, page_number: u32, search: &str, language: &str) -> Result<Members, String> {
    let number = page_number.max(1).to_string();
    let mut query = vec![("p", number.as_str()), ("content_only", "true"), ("l", language)];
    if !search.is_empty() {
        query.push(("searchKey", search));
    }
    parse_members(&page(web, &address(key, "/members", &query)?).await?)
}

pub fn parse_members(html: &str) -> Result<Members, String> {
    let Some(at) = html.find("id=\"memberList\"") else { return Err("Steam didn't send the members of this group".into()) };
    let (head, list) = html.split_at(at);
    let rows = list.split("class=\"member_block ").skip(1);
    let list = rows
        .filter_map(|block| {
            let account: u64 = between(block, "data-miniprofile=\"", "\"")?.parse().ok()?;
            let words = element(block, "<div class=\"friendSmallText\"").unwrap_or_default();
            let rank = [("rankIconOfficer", Rank::Officer), ("rankIconModerator", Rank::Moderator)].into_iter().find(|(icon, _)| block.contains(icon));
            Some(Member {
                id: account + BASE_ID,
                name: strip_tags(between(&block[block.find("class=\"linkFriend\"")?..], ">", "</a>")?),
                avatar: between(&block[block.find("class=\"playerAvatar ")?..], "<img src=\"", "\"").and_then(super::valid_http_url).unwrap_or_default(),
                presence: presence(block.split_once("class=\"playerAvatar ")?.1),
                rank: rank.map(|(_, rank)| (rank, between(block, "class=\"rank_icon\" title=\"", "\"").map(decode).unwrap_or_default())),
                lines: words.split("<br").map(|line| strip_tags(line.strip_prefix("/>").or(line.strip_prefix('>')).unwrap_or(line))).filter(|line| !line.is_empty()).collect(),
            })
        })
        .collect();
    let paging = head.rfind("class=\"group_paging\"").map_or("", |at| &head[at..]);
    let links = element(paging, "<div class=\"pageLinks\"").unwrap_or_default();
    let last = links.split("p=").skip(1).filter_map(|n| n.split('"').next()?.parse().ok()).max().unwrap_or(1);
    let here = between(links, "class=\"page_current\">", "<").and_then(|n| n.replace(',', "").parse().ok()).unwrap_or(1);
    let shown = paging.split_once(links).map_or("", |(_, rest)| rest.strip_prefix("</div>").unwrap_or(rest));
    Ok(Members { list, shown: strip_tags(shown.split("</div>").next().unwrap_or_default()), pages: last.max(here) })
}

pub(super) async fn events(web: &Web, key: &str, (year, month): (i64, u32), language: &str) -> Result<Events, String> {
    let (y, m) = (year.to_string(), month.to_string());
    let url = address(key, "/events", &[("xml", "1"), ("action", "eventFeed"), ("month", &m), ("year", &y), ("l", language)])?;
    parse_events(&page(web, &url).await?, year, month)
}

/// Days since 1 January 1970.
pub fn day_number(year: i64, month: u32, day: u32) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let (era, of_era, m) = (y.div_euclid(400), y.rem_euclid(400), (i64::from(month) + 9) % 12);
    let of_year = (153 * m + 2) / 5 + i64::from(day) - 1;
    era * 146_097 + of_era * 365 + of_era / 4 - of_era / 100 + of_year - 719_468
}

/// How far the clock of Steam's website is behind, in seconds: that of Seattle.
/// Summer time goes from the second Sunday of March to the first of November.
fn behind(year: i64, month: u32, day: u32) -> i64 {
    let sunday = |month: u32, nth: i64| {
        let first = day_number(year, month, 1);
        // 4 January 1970 was a Sunday.
        first + (3 - first).rem_euclid(7) + 7 * (nth - 1)
    };
    let today = day_number(year, month, day);
    if (sunday(3, 2)..sunday(11, 1)).contains(&today) { 7 * 3600 } else { 8 * 3600 }
}

/// The page has the day and the time in words, on the clock of Steam's website:
/// it does not know where Aurora runs.
pub fn parse_events(xml: &str, year: i64, month: u32) -> Result<Events, String> {
    if xml_field(xml, "results") != "OK" {
        return Err("Steam didn't send the events of this group".into());
    }
    let event = |block: &str| {
        let when = element(block, "<div class=\"eventDateBlock\"")?;
        let (day, clock) = when.split_once("<br").map(|(day, rest)| (strip_tags(day), strip_tags(rest.split_once('>').map_or("", |r| r.1))))?;
        let day: u32 = day.split(|c: char| !c.is_ascii_digit()).find(|n| !n.is_empty())?.parse().ok()?;
        let (hour, rest) = clock.split_once(':')?;
        let (hour, minute): (i64, i64) = (hour.trim().parse().ok()?, rest.get(..2)?.parse().ok()?);
        let hour = match rest.get(2..)?.trim().to_ascii_lowercase().as_str() {
            "am" => hour % 12,
            "pm" => hour % 12 + 12,
            _ => hour,
        };
        let title = &block[block.find("class=\"headlineLink\"")?..];
        let url = between(title, "href=\"", "\"").filter(|url| validate_steam_url(url, "steamcommunity.com").is_ok())?;
        Some(EventLine {
            id: between(block, "id=\"", "_eventBlock\"")?.parse().ok()?,
            title: strip_tags(between(title, ">", "</a>")?),
            url: url.to_string(),
            time: (day_number(year, month, day) * 86_400 + hour * 3600 + minute * 60 + behind(year, month, day)).max(0) as u64,
            about: title.rsplit_once("</a>").and_then(|(rest, _)| rest.rsplit_once('>')).map(|(_, words)| decode(words.trim())).unwrap_or_default(),
        })
    };
    let list = |tag: &str| xml.split(tag).skip(1).filter_map(event).collect();
    Ok(Events { month: xml_field(xml, "monthName"), coming: list("<event "), past: list("<expiredEvent ") })
}

/// Announcements and events, newest first. They stand on the store's host, which
/// the page of a group asks too. Everybody may read them, so no cookie goes there.
pub(super) async fn posts(group: SteamId, url: &str, offset: u32, language: &str) -> Result<Vec<GroupPost>, String> {
    if !is_clan(group) {
        return Err(NO_GROUP.into());
    }
    let account = group & 0xFFFF_FFFF;
    let query = [("clan_accountid", account.to_string()), ("appid", "0".into()), ("offset", offset.to_string()), ("count", POSTS.to_string()), ("l", language.to_string())];
    let answer = crate::http().get("https://store.steampowered.com/events/ajaxgetpartnereventspageable/").query(&query).send().await.map_err(|e| e.to_string())?;
    if !answer.status().is_success() {
        return Err(format!("Steam answered {}", answer.status()));
    }
    let v: Value = answer.json().await.map_err(|_| "Steam didn't send the announcements".to_string())?;
    parse_posts(&v, group, url)
}

pub fn parse_posts(v: &Value, group: SteamId, url: &str) -> Result<Vec<GroupPost>, String> {
    if v.get("success").and_then(|s| s.as_i64()) != Some(1) {
        return Err("Steam didn't send the announcements".into());
    }
    // A group without any has no list at all.
    let Some(events) = v.get("events").and_then(|e| e.as_array()) else { return Ok(Vec::new()) };
    let path = group_path(url).or_else(|| group_path(&group.to_string())).ok_or(NO_GROUP)?;
    let number = |v: &Value, k: &str| v.get(k).and_then(|n| n.as_u64().or_else(|| n.as_str()?.parse().ok())).unwrap_or(0);
    let post = |e: &Value| {
        let body = e.get("announcement_body")?;
        let text = |k: &str| body.get(k).and_then(|t| t.as_str()).unwrap_or_default();
        let (id, talk) = (number(body, "gid"), number(e, "forum_topic_id"));
        (number(e, "hidden") == 0 && id != 0).then(|| GroupPost {
            title: decode(text("headline")),
            kind: EventKind::from_id(number(e, "event_type") as u32),
            // An event can begin long after it was announced.
            time: Some(number(body, "posttime")).filter(|t| *t > 0).unwrap_or_else(|| number(e, "rtime32_start_time")),
            body: text("body").replace("{STEAM_CLAN_IMAGE}", "https://clan.akamai.steamstatic.com/images/"),
            url: format!("{COMMUNITY}/{path}/announcements/detail/{id}"),
            talk: (talk != 0).then(|| format!("{COMMUNITY}/{path}/eventcomments/{talk}/")),
            likes: number(e, "votes_up") as u32,
            comments: number(body, "commentcount") as u32,
        })
    };
    Ok(events.iter().filter_map(post).collect())
}

#[cfg(test)]
mod tests;
