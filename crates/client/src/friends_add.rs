//! Ways to add a friend besides the friend code, as on Steam's page "Add a
//! friend": the address of a profile, a search by name, and links that invite.

use crate::hub::decode;
use crate::market::Web;
use model::{FoundUser, FriendInvite, PeopleSearch, SteamId, account_to_steam_id, steam_id_to_account};
use net::Connection;
use proto::webui::{
    CUserAccountCreateFriendInviteTokenRequest, CUserAccountCreateFriendInviteTokenResponse, CUserAccountGetFriendInviteTokensRequest, CUserAccountGetFriendInviteTokensResponse,
    CUserAccountRedeemFriendInviteTokenRequest, CUserAccountRedeemFriendInviteTokenResponse,
};
use serde_json::Value;
use std::time::Duration;

const COMMUNITY: &str = "https://steamcommunity.com";
/// A link works once and lasts 30 days, like those that Steam's page makes.
const LASTS: u32 = 30 * 86_400;
/// Steam writes the number of an account in hex, with these letters for the
/// digits, so that it cannot be taken for a friend code.
const LETTERS: &[u8; 16] = b"bcdfghjkmnpqrtvw";
const BUSY: &str = "Steam's search isn't available right now.";
const NO_LOOKUP: &str = "Steam's profiles aren't available right now.";

/// The number of an account in a link: "wvtr-qpnm" for 4275878552.
pub fn short_code(account: u32) -> String {
    let letters: String = format!("{account:x}").chars().filter_map(|c| Some(LETTERS[c.to_digit(16)? as usize] as char)).collect();
    let (a, b) = letters.split_at(letters.len() / 2);
    format!("{a}-{b}")
}

fn account_of(code: &str) -> Option<u32> {
    let digit = |c: char| LETTERS.iter().position(|letter| *letter as char == c).and_then(|n| char::from_digit(n as u32, 16));
    let hex: String = code.chars().filter(|c| *c != '-').map(|c| digit(c.to_ascii_lowercase())).collect::<Option<_>>()?;
    (1..=8).contains(&hex.len()).then(|| u32::from_str_radix(&hex, 16).ok()).flatten().filter(|account| *account != 0)
}

/// Whom somebody wants to add, from what they typed or pasted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Who {
    Player(SteamId),
    /// The name in an address of their own: steamcommunity.com/id/NAME.
    Named(String),
    /// A link that makes friends of both when it is used.
    Invite(SteamId, String),
}

/// Reads a friend code, a SteamID, the address of a profile or a link that
/// invites. `None` for anything else.
pub fn who(text: &str) -> Option<Who> {
    let text = text.trim().trim_matches(['<', '>', '"']);
    if !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit()) {
        return match text.parse::<u64>().ok()? {
            code @ 1..=0xffff_ffff => Some(Who::Player(account_to_steam_id(code as u32))),
            id => player(id),
        };
    }
    let (scheme, bare) = text.split_once("://").map_or(("https", text), |(scheme, rest)| (scheme, rest));
    if !["https", "http"].iter().any(|known| scheme.eq_ignore_ascii_case(known)) {
        return None;
    }
    let mut parts = bare.split(['?', '#']).next()?.split('/').filter(|part| !part.is_empty());
    let host = parts.next()?.to_ascii_lowercase();
    let parts: Vec<&str> = parts.collect();
    match (host.strip_prefix("www.").unwrap_or(&host), &parts[..]) {
        ("steamcommunity.com", [kind, id, ..]) if kind.eq_ignore_ascii_case("profiles") => player(id.parse().ok()?),
        ("steamcommunity.com", [kind, name, ..]) if kind.eq_ignore_ascii_case("id") => own_name(name).map(|name| Who::Named(name.to_owned())),
        ("s.team", ["p", code, token, ..]) if token.bytes().all(|b| b.is_ascii_alphanumeric()) => Some(Who::Invite(account_to_steam_id(account_of(code)?), (*token).to_owned())),
        ("s.team", ["p", code]) => Some(Who::Player(account_to_steam_id(account_of(code)?))),
        _ => None,
    }
}

/// Only players can be friends, not groups or servers.
fn player(id: u64) -> Option<Who> {
    let account = steam_id_to_account(id);
    (account != 0 && account_to_steam_id(account) == id).then_some(Who::Player(id))
}

/// A name that can stand in the address of a profile.
fn own_name(text: &str) -> Option<&str> {
    (!text.is_empty() && text.len() <= 64 && text.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))).then_some(text)
}

/// The newest link of this account that can still be used. `create`: a new one.
pub async fn invite(conn: &Connection, me: SteamId, create: bool) -> Result<Option<FriendInvite>, String> {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    if !create {
        let all: CUserAccountGetFriendInviteTokensResponse = conn.call("UserAccount.GetFriendInviteTokens#1", &CUserAccountGetFriendInviteTokensRequest {}).await.map_err(|e| e.to_string())?;
        return Ok(newest(&all.tokens, me, now));
    }
    let req = CUserAccountCreateFriendInviteTokenRequest { invite_limit: Some(1), invite_duration: Some(LASTS), invite_note: None };
    let made: CUserAccountCreateFriendInviteTokenResponse = conn.call("UserAccount.CreateFriendInviteToken#1", &req).await.map_err(|e| e.to_string())?;
    if made.invite_token().is_empty() {
        return Err("Steam didn't make a link.".into());
    }
    Ok(Some(link(&made, me)))
}

fn link(token: &CUserAccountCreateFriendInviteTokenResponse, me: SteamId) -> FriendInvite {
    // Steam's links have the token in small letters.
    let link = format!("https://s.team/p/{}/{}", short_code(steam_id_to_account(me)), token.invite_token().to_lowercase());
    FriendInvite { link, expires: u64::from(token.time_created()) + token.invite_duration() }
}

fn newest(all: &[CUserAccountCreateFriendInviteTokenResponse], me: SteamId, now: u64) -> Option<FriendInvite> {
    let usable = all.iter().filter(|t| t.valid() && !t.invite_token().is_empty() && u64::from(t.time_created()) + t.invite_duration() > now);
    usable.max_by_key(|t| t.time_created()).map(|t| link(t, me))
}

/// Uses the link of somebody else: both are friends at once.
pub async fn redeem(conn: &Connection, steam_id: SteamId, token: &str) -> Result<(), String> {
    let req = CUserAccountRedeemFriendInviteTokenRequest { steamid: Some(steam_id), invite_token: Some(token.to_uppercase()) };
    conn.call::<_, CUserAccountRedeemFriendInviteTokenResponse>("UserAccount.RedeemFriendInviteToken#1", &req).await.map(|_| ()).map_err(|e| e.to_string())
}

/// The public profile behind `who`: its name, its picture and, if they show it,
/// the real name and the place. `None` where nobody has that address.
pub async fn find(web: Option<&Web>, who: &Who) -> Result<Option<FoundUser>, String> {
    let page = match who {
        Who::Player(id) | Who::Invite(id, _) => format!("{COMMUNITY}/profiles/{id}/"),
        Who::Named(name) => format!("{COMMUNITY}/id/{name}/"),
    };
    let http = web.map_or_else(crate::http, |web| web.http.clone());
    let error = |e: reqwest::Error| {
        tracing::debug!("profile {page}: {e}");
        NO_LOOKUP.to_owned()
    };
    let answer = http.get(&page).query(&[("xml", "1"), ("l", "english")]).timeout(Duration::from_secs(8)).send().await.map_err(error)?;
    let xml = answer.error_for_status().map_err(error)?.text().await.map_err(error)?;
    let found = if matches!(who, Who::Player(_) | Who::Invite(..)) && belongs_to_nobody(&xml) { None } else { read_profile(&xml)? };
    match (&found, who) {
        // Another person than the one who was asked for must not get the invitation.
        (Some(user), Who::Player(id) | Who::Invite(id, _)) if user.steam_id != *id => Err(NO_LOOKUP.into()),
        _ => Ok(found),
    }
}

/// Whether this is what Steam answers for a number without an account. Unlike a
/// name that nobody has, it gets a page that speaks of a failure.
/// shortcut: a real failure of Steam may look the same, so no text may say for
/// certain that the account does not exist.
fn belongs_to_nobody(page: &str) -> bool {
    page.contains("Failed loading profile data")
}

fn read_profile(xml: &str) -> Result<Option<FoundUser>, String> {
    let field = |name: &str| {
        let value = between(xml, &format!("<{name}>"), &format!("</{name}>"))?;
        let value = value.strip_prefix("<![CDATA[").and_then(|v| v.strip_suffix("]]>")).map_or_else(|| decode(value), str::to_owned);
        Some(value.trim().to_owned()).filter(|v| !v.is_empty())
    };
    if xml.contains("<response>") && field("error").is_some_and(|e| e.contains("could not be found")) {
        return Ok(None);
    }
    let id: SteamId = field("steamID64").and_then(|id| id.parse().ok()).filter(|id| player(*id).is_some()).ok_or(NO_LOOKUP)?;
    let details = [field("realname"), field("location")].into_iter().flatten().collect::<Vec<_>>().join("\n");
    Ok(Some(FoundUser { steam_id: id, name: field("steamID").unwrap_or_default(), avatar: field("avatarFull").unwrap_or_default(), details, matched: String::new() }))
}

/// People whose name fits `text`, as Steam's page for that finds them: 20 on each
/// `page`, the first is 1. What is said about them is in `language`.
pub async fn search(web: &Web, text: &str, page: u32, language: &str) -> Result<PeopleSearch, String> {
    let page_text = page.to_string();
    let error = |e: reqwest::Error| {
        tracing::debug!("search for people: {e}");
        BUSY.to_owned()
    };
    let query = [("text", text), ("filter", "users"), ("sessionid", &web.session_id), ("steamid_user", "false"), ("page", &page_text), ("l", language)];
    let answer = web.http.get(format!("{COMMUNITY}/search/SearchCommunityAjax")).query(&query).timeout(Duration::from_secs(8)).send().await.map_err(error)?;
    let answer: Value = answer.json().await.map_err(error)?;
    read_search(&answer, text, page)
}

fn read_search(answer: &Value, text: &str, page: u32) -> Result<PeopleSearch, String> {
    if answer["success"] != 1 && answer["success"] != true {
        return Err(BUSY.into());
    }
    let count = &answer["search_result_count"];
    let total = count.as_u64().or_else(|| count.as_str()?.parse().ok()).unwrap_or(0) as u32;
    Ok(PeopleSearch { text: text.to_owned(), page, total, people: rows(answer["html"].as_str().unwrap_or_default()) })
}

/// The rows in what Steam's search answers.
fn rows(html: &str) -> Vec<FoundUser> {
    let row = |row: &str| {
        let account: u32 = attr(row, "data-miniprofile")?.parse().ok()?;
        let info = &row[row.find("searchPersonaInfo")?..];
        let name = &info[info.find("searchPersonaName")?..];
        let avatar = row.find("<img").and_then(|at| attr(&row[at..], "src")).unwrap_or_default();
        // Under the name are the real name and the country. The button and the
        // older names come after them.
        let after = name.split_once("</a>")?.1;
        let details = after.split("search_result_friend").next()?.split("search_match_info").next()?;
        let matched = after.split_once("search_match_info\">").map_or(String::new(), |(_, why)| lines(why));
        Some(FoundUser { steam_id: account_to_steam_id(account), name: decode(between(name, ">", "</a>")?.trim()), avatar, details: lines(details), matched })
    };
    html.split("class=\"search_row").skip(1).filter_map(row).collect()
}

fn attr(html: &str, name: &str) -> Option<String> {
    between(html, &format!("{name}=\""), "\"").map(decode)
}

fn between<'a>(text: &'a str, start: &str, end: &str) -> Option<&'a str> {
    text.split_once(start)?.1.split_once(end).map(|(inside, _)| inside)
}

/// The words of a piece of HTML, each block on a line of its own.
fn lines(html: &str) -> String {
    let mut out = String::new();
    for (n, piece) in html.split('<').enumerate() {
        let (tag, words) = if n == 0 { ("", piece) } else { piece.split_once('>').unwrap_or((piece, "")) };
        if ["br", "div", "/div"].iter().any(|block| tag.starts_with(block)) {
            out.push('\n');
        }
        out.push_str(words);
    }
    let words = decode(&out).replace('\u{a0}', " ");
    words.lines().map(|line| line.split_whitespace().collect::<Vec<_>>().join(" ")).filter(|line| !line.is_empty()).collect::<Vec<_>>().join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: SteamId = 76561197960265728 + 4275878552;

    #[test]
    fn whatever_names_a_player_is_read() {
        let named = |name: &str| Some(Who::Named(name.into()));
        for (text, found) in [
            ("4275878552", Some(Who::Player(ID))),
            (" 76561202236144280 ", Some(Who::Player(ID))),
            ("https://steamcommunity.com/profiles/76561202236144280/", Some(Who::Player(ID))),
            ("steamcommunity.com/profiles/76561202236144280?l=french#top", Some(Who::Player(ID))),
            ("HTTP://www.SteamCommunity.com/ID/some_body/friends", named("some_body")),
            ("<https://steamcommunity.com/id/some-body>", named("some-body")),
            ("https://s.team/p/wvtr-qpnm", Some(Who::Player(ID))),
            ("s.team/p/wvtr-qpnm/HJKMNPQR", Some(Who::Invite(ID, "HJKMNPQR".into()))),
            ("https://s.team/p/wvtr-qpnm/hjkmnpqr?x=1", Some(Who::Invite(ID, "hjkmnpqr".into()))),
        ] {
            assert_eq!(who(text), found, "{text}");
        }
        for text in [
            "", "0", "somebody", "somebody else", "76561197960265728", "103582791429521412", "99999999999999999999999",
            "https://steamcommunity.com/id/", "https://steamcommunity.com/id/../x", "https://steamcommunity.com/id/a%2fb", "https://steamcommunity.com/groups/x",
            "https://steamcommunity.com.evil.example/id/x", "https://steamcommunity.com@evil.example/id/x", "steam://url/SteamIDPage/1", "https://s.team/p/hello", "https://s.team/p/wvtr-qpnm/a%20b",
        ] {
            assert_eq!(who(text), None, "{text}");
        }
    }

    #[test]
    fn a_link_names_its_account() {
        assert_eq!(short_code(4275878552), "wvtr-qpnm");
        for account in [1, 22_202, 4_275_878_552, u32::MAX] {
            assert_eq!(account_of(&short_code(account)), Some(account));
        }
        assert_eq!((account_of("hello"), account_of(""), account_of("bbbb"), account_of("wvtrqpnmwvtr")), (None, None, None, None));
    }

    #[test]
    fn the_newest_link_that_still_works_is_shown() {
        let token = |name: &str, made: u32, valid| CUserAccountCreateFriendInviteTokenResponse { invite_token: Some(name.into()), invite_limit: Some(1), invite_duration: Some(100), time_created: Some(made), valid: Some(valid) };
        let all = [token("OLD", 10, true), token("NEW", 60, true), token("USED", 70, false), token("", 80, true)];
        assert_eq!(newest(&all, ID, 90), Some(FriendInvite { link: "https://s.team/p/wvtr-qpnm/new".into(), expires: 160 }));
        assert_eq!(newest(&all[..1], ID, 200), None);
    }

    #[test]
    fn a_profile_is_read_also_when_it_is_private() {
        let xml = r#"<?xml version="1.0"?><profile><steamID64>76561202236144280</steamID64><steamID><![CDATA[Ada & Co]]></steamID><privacyState>friendsonly</privacyState><avatarFull><![CDATA[https://avatars.example/a_full.jpg]]></avatarFull></profile>"#;
        let found = read_profile(xml).unwrap().unwrap();
        assert_eq!((found.steam_id, &found.name[..], &found.avatar[..], &found.details[..]), (ID, "Ada & Co", "https://avatars.example/a_full.jpg", ""));
        let open = xml.replace("</profile>", "<realname><![CDATA[Ada L.]]></realname><location><![CDATA[London, United Kingdom]]></location></profile>");
        assert_eq!(read_profile(&open).unwrap().unwrap().details, "Ada L.\nLondon, United Kingdom");
        let missing = "<response><error><![CDATA[The specified profile could not be found.]]></error></response>";
        assert_eq!(read_profile(missing).unwrap(), None);
        assert!(read_profile("<html>Steam is down</html>").is_err());
        assert!(belongs_to_nobody("<h1>Sorry!</h1><h3>Failed loading profile data, please try again later.</h3>") && !belongs_to_nobody(xml) && !belongs_to_nobody(missing));
    }

    #[test]
    fn the_rows_of_a_search_are_read() {
        let html = r##"<div class="search_row" data-panel="{}"><div class="mediumHolder_default" data-miniprofile="1234"><div class="avatarMedium"><a href="https://steamcommunity.com/id/ea"><img src="https://avatars.example/a.jpg"></a></div></div><div class="searchPersonaInfo"><a class="searchPersonaName" href="https://steamcommunity.com/id/ea">EA &amp; co</a><br />John Smith<br />Moscow, Russia&nbsp;<img src="flag.gif"></div><div class="search_result_friend"><a href="#"><span>Add as friend</span></a></div><div class="search_match_info"><div>Also known as: <span>eee</span></div></div></div><div class="search_row">broken</div>"##;
        let found = read_search(&serde_json::json!({ "success": 1, "search_result_count": "41", "html": html }), "ea", 2).unwrap();
        assert_eq!((found.total, found.page, found.people.len()), (41, 2, 1));
        let person = &found.people[0];
        assert_eq!((person.steam_id, &person.name[..], &person.avatar[..], &person.details[..]), (account_to_steam_id(1234), "EA & co", "https://avatars.example/a.jpg", "John Smith\nMoscow, Russia"));
        assert_eq!(person.matched, "Also known as: eee");
        assert!(read_search(&serde_json::json!({ "success": 21 }), "ea", 1).is_err());
    }
}
