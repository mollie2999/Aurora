//! Pages in the form Steam sends, with invented names, ids and tokens.

use super::*;

const GROUP: SteamId = 103582791429521412;

const LIST: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><memberList>
<groupID64>103582791429521412</groupID64>
<groupDetails>
	<groupName><![CDATA[Night Owls &amp; Friends]]></groupName>
	<groupURL><![CDATA[nightowls]]></groupURL>
	<headline><![CDATA[Late games only]]></headline>
	<summary><![CDATA[We play <b>after midnight</b>.<br>Bring tea.]]></summary>
	<avatarFull><![CDATA[https://avatars.akamai.steamstatic.com/aa_full.jpg]]></avatarFull>
	<memberCount>1,204</memberCount>
	<membersInChat>12</membersInChat>
	<membersInGame>31</membersInGame>
	<membersOnline>96</membersOnline>
</groupDetails>
<memberCount>1300</memberCount>
<members><steamID64>76561197960265729</steamID64><steamID64>76561197960265828</steamID64></members>
</memberList>"#;

/// The front of the same group, as somebody who may write a comment gets it.
const FRONT: &str = r#"<div class="grouppage_member_tiles"><div class="member_tile_row">
<img class="member_tile" src="https://community.fastly.steamstatic.com/public/shared/images/trans.gif" data-delayed-image-group="member_tiles" data-delayed-image="https://avatars.fastly.steamstatic.com/b1_medium.jpg" alt="">
<img class="member_tile" src="https://community.fastly.steamstatic.com/public/shared/images/trans.gif" data-delayed-image-group="member_tiles" data-delayed-image="https://avatars.fastly.steamstatic.com/b2_medium.jpg" alt=""></div></div>
<div class="grouppage_header_name" style="font-size: 30px;">
	Night Owls &amp; Friends	<span class="grouppage_header_abbrev" style="font-size: 21px;">OWLS</span></div>
<form name="join_group_form" id="join_group_form" method="POST" action="https://steamcommunity.com/groups/nightowls">
	<input type="hidden" name="action" value="join"><input type="hidden" name="sessionID" value="sample"></form>
<div class="grouppage_join_area rightbox">
	<a href="javascript:document.forms['join_group_form'].submit();" class="btn_green_white_innerfade btn_medium"><span>Demander à rejoindre</span></a></div>
<div class="grouppage_resp_stats"><div class="groupstat"><div class="label">Fondé le</div><div class="data">9 août 2007</div></div></div>
<div class="group_content group_announcements"><div class="group_content_header"><div class="group_content_header_viewmore">
	<a href="https://steamcommunity.com/groups/nightowls/announcements">TOUT VOIR</a> (1,018)</div>ANNONCES</div>
<div class="group_overview_announcement first"><div class="group_overview_announcement_content">
	<a class="large_title" href="https://steamcommunity.com/groups/nightowls/announcements/detail/501">Tournament &amp; tea</a>
	<div class="group_overview_announcement_footer">2 novembre - <span data-miniprofile="101">Nova</span> |
		2 commentaires </div>
	<p class="group_body_links"><p class="bb_paragraph">Sign up <b>today</b>.</p> </p></div>
	<div class="group_overview_announcement_readmore"><a class="readmore_link" href="https://steamcommunity.com/groups/nightowls/announcements/detail/501">Lire</a></div></div>
<div class="group_overview_announcement "><div class="group_overview_announcement_content">
	<a class="large_title" href="https://evil.example/detail/9">Not from here</a></div></div></div>
<textarea id="commentthread_Clan_103582791429521412_textarea"></textarea>
<div class="membergrid"><div class="member_sectionheader"><img src="https://community.fastly.steamstatic.com/public/images/skin_1/iconAdmin.gif" width="14" height="11" > Administrators </div>
	<div class="playerAvatar in-game"  data-miniprofile="1"><a href="https://steamcommunity.com/id/one"><img src="https://avatars.fastly.steamstatic.com/c1.jpg" srcset="x"></a></div>
	<div class="playerAvatar offline"  data-miniprofile="100"><a href="https://steamcommunity.com/id/two"><img src="https://avatars.fastly.steamstatic.com/c2.jpg"></a></div>
	<div class="member_sectionheader"> Moderators </div><div style="clear: inline-start;"></div></div>
<div class="rightcol responsive_local_menu"><div class="rightbox">
	<div class="groupstat"><div class="label">Fondé le</div><div class="data">9 août 2007</div></div>
	<div class="groupstat wide_label"><div class="label">Pays</div><div class="data">France&nbsp; <img src="https://community.fastly.steamstatic.com/public/images/countryflags/fr.gif"></div></div>
	<div class="group_associated_game ellipsis"><div class="group_associated_game_icon"><a href="https://steamcommunity.com/app/620"><img src="https://shared.fastly.steamstatic.com/i.jpg"></a></div>
	<a href="https://steamcommunity.com/app/620" class="hoverunderline">
		Portal 2 </a></div></div></div>"#;

#[test]
fn reads_a_group_from_its_list_and_its_front() {
    let mut g = parse_group(LIST).unwrap();
    assert_eq!((g.id, g.name.as_str(), g.url.as_str(), g.headline.as_str()), (GROUP, "Night Owls & Friends", "nightowls", "Late games only"));
    assert_eq!((g.members, g.in_game, g.online, g.in_chat), (1204, 31, 96, 12));
    assert_eq!((g.member_ids.len(), g.summary.as_str()), (2, "We play <b>after midnight</b>.<br>Bring tea."));
    parse_front(FRONT, &mut g);
    assert_eq!((g.abbreviation.as_str(), &g.join), ("OWLS", &Join::Button("Demander à rejoindre".into())));
    assert_eq!(g.faces, ["https://avatars.fastly.steamstatic.com/b1_medium.jpg", "https://avatars.fastly.steamstatic.com/b2_medium.jpg"]);
    // The part for phones has the date too, and it counts once.
    assert_eq!(g.facts, [("Fondé le".into(), "9 août 2007".into()), ("Pays".into(), "France".into())]);
    assert_eq!(g.games, [(620, "Portal 2".into(), "https://shared.fastly.steamstatic.com/i.jpg".into())]);
    // A part without anybody is left out, and so is an announcement of another site.
    assert_eq!(g.people.len(), 1);
    let (title, list) = &g.people[0];
    assert_eq!((title.as_str(), list.iter().map(|m| (m.id, m.presence)).collect::<Vec<_>>()), ("Administrators", vec![(76561197960265729, Presence::InGame), (76561197960265828, Presence::Offline)]));
    let news = Announced {
        title: "Tournament & tea".into(),
        url: "https://steamcommunity.com/groups/nightowls/announcements/detail/501".into(),
        about: "2 novembre - Nova | 2 commentaires".into(),
        html: r#"<p class="bb_paragraph">Sign up <b>today</b>.</p>"#.into(),
    };
    assert_eq!((g.news_total, g.news.as_slice(), g.may_comment), (1018, &[news][..], true));
}

#[test]
fn says_how_to_get_into_a_group() {
    let read = |html: &str| {
        let mut g = parse_group(LIST).unwrap();
        parse_front(html, &mut g);
        (g.join, g.may_comment)
    };
    let invited = r#"<div class="grouppage_join_area"><img src="https://community.fastly.steamstatic.com/public/images/groups/icon_inviteonly.png">Membership by invitation only</div>"#;
    assert_eq!(read(invited), (Join::InviteOnly, false));
    assert_eq!(read("<div>what a member gets, without such a place</div>"), (Join::Unknown, false));
}

#[test]
fn a_group_that_is_gone_says_so() {
    assert_eq!(parse_group("<html>error</html>").unwrap_err(), "Steam didn't send this group. It may be private or gone.");
    // A person is no group.
    assert!(parse_group(&LIST.replace("103582791429521412", "76561197960265729")).is_err());
}

#[test]
fn only_names_and_numbers_become_addresses() {
    assert_eq!(group_path("103582791429521412").unwrap(), "gid/103582791429521412");
    assert_eq!(group_path("night-owls_7").unwrap(), "groups/night-owls_7");
    // Names of digits only, and the id of a person.
    for name in ["1337", "007", "76561197960265729", "99999999999999999999999"] {
        assert_eq!(group_path(name).unwrap(), format!("groups/{name}"));
    }
    for bad in ["", "../market", "a/b", "a?b", "a b", "é"] {
        assert_eq!(group_path(bad), None, "{bad}");
    }
    assert_eq!(address("nightowls", "/members", &[("p", "2"), ("searchKey", "a&b=c")]).unwrap(), "https://steamcommunity.com/groups/nightowls/members?p=2&searchKey=a%26b%3Dc");
}

const PEOPLE: &str = r##"<div class="group_paging"><div class="pageLinks">
<a class='pagebtn' href="https://steamcommunity.com/groups/nightowls/members/?p=1">&lt;</a><a class="pagelink" href="https://steamcommunity.com/groups/nightowls/members/?p=1">1</a><span class="page_current">2</span><a class="pagelink" href="https://steamcommunity.com/groups/nightowls/members/?p=26">26</a> </div>
44 - 86 of 1,204 Members </div>
<div id="memberList">
<div class="member_block " data-miniprofile="1"><div class="rank_icon" title="Group Owner"><img class="officerIcon" src="https://community.fastly.steamstatic.com/public/images/skin_1/rankIconOfficer.gif"></div>
	<div class="playerAvatar in-game"><a href="https://steamcommunity.com/id/one"><img src="https://avatars.fastly.steamstatic.com/c1.jpg"></a></div>
	<div class="member_block_content  in-game"><div><a class="linkFriend" href="https://steamcommunity.com/id/one">Ferris &lt;3</a></div><div class="friendSmallText">In-Game<br/>Portal 2</div></div></div>
<div class="member_block last" data-miniprofile="100"><div class="rank_icon" title="Group Moderator"><img class="officerIcon" src="https://community.fastly.steamstatic.com/public/images/skin_1/rankIconModerator.gif"></div>
	<div class="playerAvatar online"><a href="https://steamcommunity.com/id/two"><img src="https://avatars.fastly.steamstatic.com/c2.jpg"></a></div>
	<div class="member_block_content  online"><div><a class="linkFriend" href="https://steamcommunity.com/id/two">Nova</a></div><div class="friendSmallText">Online</div></div></div>
<div class="member_block " data-miniprofile="101"><div class="playerAvatar offline"><a href="https://steamcommunity.com/id/three"><img src="file:///etc/passwd"></a></div>
	<div class="member_block_content  offline"><div><a class="linkFriend" href="https://steamcommunity.com/id/three">Pixel</a></div><div class="friendSmallText">Offline</div></div></div>
</div><div class="group_paging"><div class="pageLinks"></div>44 - 86 of 1,204 Members</div>"##;

#[test]
fn reads_a_page_of_members() {
    let m = parse_members(PEOPLE).unwrap();
    assert_eq!((m.shown.as_str(), m.pages, m.list.len()), ("44 - 86 of 1,204 Members", 26, 3));
    let owner = &m.list[0];
    assert_eq!((owner.id, owner.name.as_str(), owner.presence), (76561197960265729, "Ferris <3", Presence::InGame));
    assert_eq!((owner.rank.clone(), owner.lines.as_slice()), (Some((Rank::Officer, "Group Owner".into())), &["In-Game".to_string(), "Portal 2".to_string()][..]));
    assert_eq!(m.list[1].rank, Some((Rank::Moderator, "Group Moderator".into())));
    // Only pictures from the web are shown.
    assert_eq!((m.list[2].rank.clone(), m.list[2].avatar.as_str()), (None, ""));
    // The last page has no link to itself.
    let last = PEOPLE.replace(r#"<a class="pagelink" href="https://steamcommunity.com/groups/nightowls/members/?p=26">26</a>"#, "");
    assert_eq!(parse_members(&last).unwrap().pages, 2);
    assert!(parse_members("<html>sign in</html>").is_err());
}

#[test]
fn reads_announcements_with_numbers_and_with_texts() {
    let v = serde_json::json!({ "success": 1, "events": [
        { "gid": "7", "event_type": 12, "rtime32_start_time": 1_798_076_160, "hidden": 0, "forum_topic_id": "3001", "votes_up": 546,
          "announcement_body": { "gid": "501", "headline": "Doors &amp; keys", "posttime": 1_798_076_211, "body": "[p]New[/p][img]{STEAM_CLAN_IMAGE}/1/a.png[/img]", "commentcount": 18 } },
        { "gid": 0, "event_type": 28, "rtime32_start_time": 1_526_679_394, "hidden": 0, "forum_topic_id": null, "votes_up": 246,
          "announcement_body": { "gid": "502", "headline": "Old one", "posttime": "1526679394", "body": "Hi", "commentcount": "3" } },
        { "gid": "9", "event_type": 28, "hidden": 1, "announcement_body": { "gid": "503", "headline": "Not yet" } },
        { "gid": "10", "event_type": 28, "hidden": 0, "announcement_body": null },
    ]});
    let list = parse_posts(&v, GROUP, "nightowls").unwrap();
    assert_eq!(list.iter().map(|p| (p.title.as_str(), p.kind, p.time, p.likes, p.comments)).collect::<Vec<_>>(), [("Doors & keys", EventKind::SmallUpdate, 1_798_076_211, 546, 18), ("Old one", EventKind::News, 1_526_679_394, 246, 3)]);
    assert_eq!(list[0].url, "https://steamcommunity.com/groups/nightowls/announcements/detail/501");
    assert_eq!(list[0].talk.as_deref(), Some("https://steamcommunity.com/groups/nightowls/eventcomments/3001/"));
    assert!(list[0].body.contains("https://clan.akamai.steamstatic.com/images/"));
    assert_eq!(list[1].talk, None);
    // A group without announcements, and an answer that is none.
    assert!(parse_posts(&serde_json::json!({ "success": 1 }), GROUP, "nightowls").unwrap().is_empty());
    assert!(parse_posts(&serde_json::json!({ "success": 42 }), GROUP, "nightowls").is_err());
}

#[test]
fn days_are_counted_from_1970() {
    assert_eq!([(1970, 1, 1), (1970, 1, 4), (2000, 2, 29), (2026, 12, 24), (1969, 12, 31)].map(|(y, m, d)| day_number(y, m, d)), [0, 3, 11_016, 20_811, -1]);
}

#[test]
fn reads_the_events_of_a_month_on_the_clock_of_steams_website() {
    let block = |tag: &str, id: u64, when: &str, clock: &str, title: &str| {
        format!(
            r#"<{tag} eventID="{id}"><![CDATA[<div class="eventBlock" id="{id}_eventBlock"><div class="eventLeftBlock">&nbsp;</div>
<div class="eventDateBlock"><span class="hiliteTextRed">{when}</span><br /><span class="eventDateTime">{clock}</span></div>
<div class="eventBlockIcon"><div class="playerAvatar"><a href="https://steamcommunity.com/groups/nightowls/events/{id}"><img src="https://community.fastly.steamstatic.com/x.jpg" /></a></div></div>
<div class="eventBlockTitle"><a class="headlineLink" href="https://steamcommunity.com/groups/nightowls/events/{id}">{title}</a><br /><span class="eventSmallText"></span>
<a href="https://steamcommunity.com/groups/nightowls/events/{id}">3 commentaires...</a></div><br clear="left" /></div>]]></{tag}>"#
        )
    };
    let feed = |blocks: &str| format!(r#"<?xml version="1.0"?><response><results><![CDATA[OK]]></results><bPastMonth><![CDATA[0]]></bPastMonth><monthName><![CDATA[décembre]]></monthName><year><![CDATA[2026]]></year>{blocks}<eventCount><![CDATA[1]]></eventCount></response>"#);
    let xml = feed(&(block("event", 7, "Thursday 31", "12:00am", "New &amp; old year") + &block("expiredEvent", 6, "Wednesday 23", "05:36pm", "Chess") + &block("expiredEvent", 5, "?", "", "Broken")));
    let e = parse_events(&xml, 2026, 12).unwrap();
    assert_eq!(e.month, "décembre");
    // 23 December, 17:36 in Seattle, is 1:36 of the next day at Greenwich.
    let chess = EventLine { id: 6, title: "Chess".into(), url: "https://steamcommunity.com/groups/nightowls/events/6".into(), time: 1_798_076_160, about: "3 commentaires...".into() };
    assert_eq!(e.past, [chess], "one without a day is left out");
    assert_eq!(e.coming.iter().map(|e| (e.title.as_str(), e.time)).collect::<Vec<_>>(), [("New & old year", 1_798_704_000)]);
    // In summer that clock is an hour closer. It changed on 8 March and on 1 November.
    assert_eq!([(3, 7), (3, 8), (7, 1), (10, 31), (11, 1)].map(|(m, d)| behind(2026, m, d) / 3600), [8, 7, 7, 7, 8]);
    assert!(parse_events("<html></html>", 2026, 12).is_err());
}
