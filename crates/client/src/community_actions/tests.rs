//! Pages and answers in the form Steam sends, with invented names, ids and tokens.

use super::*;

const ME: SteamId = 76561197960265729;
const GROUP: SteamId = 103582791429521412;

#[test]
fn a_group_is_no_person_and_its_relation_has_a_name() {
    use ClanRelationship as R;
    assert!(is_clan(GROUP) && !is_clan(ME) && !is_clan(0));
    for (n, r) in [(0, R::None), (1, R::Blocked), (2, R::Invited), (3, R::Member), (4, R::Kicked), (5, R::KickAcknowledged), (6, R::PendingApproval), (7, R::RequestDenied), (9, R::Other(9))] {
        assert_eq!(R::from_u32(n), r);
    }
}

#[tokio::test]
async fn an_invitation_is_answered_the_way_steams_client_does() {
    let (conn, mut sent) = Connection::loopback();
    // Nobody answers here: only what goes out counts.
    let answer = tokio::spawn(async move { answer_invite(&conn, GROUP, true).await });
    let packet = net::Packet::decode(&sent.recv().await.unwrap()).unwrap().unwrap();
    assert_eq!(packet.header.target_job_name(), "Clan.RespondToClanInvite#1");
    // The id as eight bytes under number 1, the choice under number 2.
    let mut raw = vec![0x09];
    raw.extend(GROUP.to_le_bytes());
    raw.extend([0x10, 0x01]);
    assert_eq!(packet.body, raw);
    answer.abort();
    assert_eq!(answer_invite(&Connection::loopback().0, ME, true).await.unwrap_err(), NO_GROUP);
}

/// A forum of a game as somebody who is signed in gets it.
const FORUM: &str = r##"<script>
InitializeForum( "General_1000", {"owner":"1000","type":"General","feature":"0","gidforum":"86","forum_display_name":"General Discussions","forum_url":"https:\/\/steamcommunity.com\/app\/620\/discussions\/0\/","is_public":1,"permissions":{"can_view":1,"can_post":1,"can_reply":1,"is_banned":0},"appid":620,"start":0,"total_count":221,"pagesize":15}, 'https://steamcommunity.com/forum/1000/General/' );
</script>
<form id="forum_General_1000_newtopic_form" method="POST" action="https://steamcommunity.com" onsubmit="return false;">
	<input type="hidden" name="sessionid" value="sample"><input type="hidden" name="appid" value="620">
	<input name="topic" type="text" placeholder="enter a title" class="forum_topic_input"><br>
	<textarea rows="3" cols="40" class="forumtopic_reply_textarea" name="text" placeholder="say something"></textarea>
	Post in: <select name="subforum" class="gray_bevel subforum_select_control">
		<option value="General_0" data-forumtype="General" data-gidfeature="0" selected>General Discussions</option>
		<option value="Workshop_18446744073709551615" data-forumtype="Workshop" >Workshop &amp; Mods</option>
		<option value="Trading_18446744073709551615" data-forumtype="Trading" >Trading</option>
	</select>
</form>"##;

/// A forum of a group: no game, not the first one, round buttons for the choice.
const GROUP_FORUM: &str = r##"<script>
InitializeForum( "General_2000_3", {"owner":"2000","type":"General","feature":"3","forum_display_name":"Feedback","forum_url":"https:\/\/steamcommunity.com\/groups\/nightowls\/discussions\/3\/","permissions":{"can_view":1,"can_post":1,"can_reply":1,"is_banned":0},"start":0,"total_count":7,"pagesize":15}, 'https://steamcommunity.com/forum/2000/General/' );
</script>
<form id="forum_General_2000_3_newtopic_form" method="POST" onsubmit="return false;">
	<input type="hidden" name="sessionid" value="sample"><input name="topic" type="text"><textarea name="text"></textarea>
	<div class="subforum_select_area"><div class="subforum_radios_label">Post in:</div>
	<div class="subforum_radio_ctn"><input type="radio" name="subforum" id="a" value="General_1"><label for="a"><div class="subforum_radio_name">General Discussions</div><div class="subforum_radio_topics">10 topics</div></label></div>
	<div class="subforum_radio_ctn"><input type="radio" name="subforum" id="b" value="General_3" checked="checked"><label for="b"><div class="subforum_radio_name">Feedback</div></label></div></div>
</form>"##;

const SIGNED_OUT: &str = r##"InitializeForum( "General_1000", {"owner":"1000","type":"General","feature":"0","forum_url":"https:\/\/steamcommunity.com\/app\/620\/discussions\/0\/","permissions":{"can_view":1,"can_post":1,"can_reply":1,"is_banned":0},"appid":620}, 'https://steamcommunity.com/forum/1000/General/' );
<div class="forum_newtopic_box">You need to <a href="https://steamcommunity.com/login/">sign in</a> to do that.</div>"##;

#[test]
fn reads_the_form_for_a_new_discussion() {
    let f = parse_new_topic(FORUM).unwrap();
    assert_eq!((f.owner.as_str(), f.forum_type.as_str(), f.feature.as_str(), f.app_id), ("1000", "General", "0", Some(620)));
    assert_eq!(f.forum_url, "https://steamcommunity.com/app/620/discussions/0/");
    assert!(f.has_form && f.can_post && !f.banned);
    assert_eq!(f.subforums.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["General Discussions", "Workshop & Mods", "Trading"]);
    assert_eq!(f.default_subforum().unwrap().value, "General_0");
    let g = parse_new_topic(GROUP_FORUM).unwrap();
    assert_eq!((g.owner.as_str(), g.feature.as_str(), g.app_id, g.subforums.len()), ("2000", "3", None, 2));
    assert_eq!(g.default_subforum().unwrap().name, "Feedback");
    let out = parse_new_topic(SIGNED_OUT).unwrap();
    assert!(!out.has_form);
    assert_eq!(new_topic_form(&out, "s", "a", "b", None).unwrap_err(), "Sign in to start a discussion.");
    assert!(parse_new_topic("<html>no forum here</html>").is_none());
}

#[test]
fn builds_the_form_of_a_new_discussion() {
    let f = parse_new_topic(FORUM).unwrap();
    let (url, fields) = new_topic_form(&f, "abc123", "  A title ", " Some [b]text[/b]\n", Some("Trading_18446744073709551615")).unwrap();
    assert_eq!(url, "https://steamcommunity.com/forum/1000/General/createtopic/0/");
    let field = |k, v: &str| (k, v.to_string());
    assert_eq!(fields, [field("sessionid", "abc123"), field("appid", "620"), field("topic", "A title"), field("text", "Some [b]text[/b]"), field("subforum", "Trading_18446744073709551615")]);
    // A group has its own number in the address and no game.
    let (url, fields) = new_topic_form(&parse_new_topic(GROUP_FORUM).unwrap(), "s", "t", "b", None).unwrap();
    assert_eq!(url, "https://steamcommunity.com/forum/2000/General/createtopic/3/");
    assert_eq!(fields.last().unwrap(), &field("subforum", "General_3"));
    assert!(fields.iter().all(|(k, _)| *k != "appid"));
}

#[test]
fn a_discussion_that_cant_be_posted_is_not_sent() {
    let f = parse_new_topic(FORUM).unwrap();
    let why = |f: &NewTopicForm, title, text, forum| new_topic_form(f, "s", title, text, forum).unwrap_err();
    assert_eq!(why(&f, "  ", "b", None), "Give your discussion a title.");
    assert_eq!(why(&f, "t", "\n ", None), "Write something first.");
    assert_eq!(why(&f, "t", "b", Some("Evil_1")), "This forum can't be written in here.");
    assert_eq!(why(&NewTopicForm { banned: true, ..f.clone() }, "t", "b", None), "You are banned from this place.");
    assert_eq!(why(&NewTopicForm { can_post: false, ..f.clone() }, "t", "b", None), "You can't write in this place.");
    assert_eq!(why(&NewTopicForm { owner: "1/../2".into(), ..f }, "t", "b", None), "This forum can't be written in here.");
}

#[test]
fn reads_what_steam_says_about_a_new_discussion() {
    let url = "https://steamcommunity.com/app/620/discussions/0/5551234/";
    assert_eq!(topic_answer(&format!(r#"{{"success":1,"topic_url":"{url}"}}"#)), Ok(url.to_string()));
    for (body, why) in [
        (r#"{"success":2,"error":"That title is too long."}"#, "That title is too long."),
        (r#"{"success":84}"#, "You are posting too often. Wait a little and try again."),
        (r#"{"success":15}"#, "You can't write in this place."),
        (r#"{"success":5}"#, "Steam refused it (error 5)"),
        // Nobody knows what became of it: another site's address, no address, no answer.
        (r#"{"success":1,"topic_url":"https://evil.example/x"}"#, UNSURE),
        (r#"{"success":1}"#, UNSURE),
        ("<html>sign in</html>", UNSURE),
    ] {
        assert_eq!(topic_answer(body).unwrap_err(), why, "{body}");
    }
}

#[test]
fn an_answer_goes_where_the_page_of_the_discussion_says() {
    let page = r#"<script>$J( function() { InitializeCommentThread( "ForumTopic", "ForumTopic_103582791440692154_48_58", {"feature":"48","feature2":"58","owner":"103582791440692154","total_count":4,"pagesize":15,"extended_data":"{\"topic_permissions\":{\"can_reply\":1}}","oldestfirst":true}, 'https://steamcommunity.com/comment/ForumTopic/', 40 ); } );</script>"#;
    let t = reply_target(page).unwrap();
    assert_eq!((t.owner.as_str(), t.feature.as_str(), t.topic.as_str(), t.page_size), ("103582791440692154", "48", "58", 15));
    let (url, fields) = reply_form(&t, "abc", " Same here. \n").unwrap();
    assert_eq!(url, "https://steamcommunity.com/comment/ForumTopic/post/103582791440692154/48/");
    let field = |k, v: &str| (k, v.to_string());
    assert_eq!(
        fields,
        [field("comment", "Same here."), field("count", "15"), field("sessionid", "abc"), field("extended_data", r#"{"topic_permissions":{"can_reply":1}}"#), field("feature2", "58"), field("oldestfirst", "true"), field("include_raw", "true")]
    );
    assert!(reply_form(&t, "abc", " \n").is_err());
    assert!(reply_form(&ReplyTarget { feature: "4/8".into(), ..t }, "abc", "x").is_err());
    assert_eq!(reply_target(&page.replace(r#""owner":"103582791440692154""#, r#""owner":"../x""#)), None);
}

#[test]
fn a_comment_goes_to_a_group_and_never_to_a_person() {
    let (url, fields) = group_comment_form(GROUP, "abc", "Hello").unwrap();
    assert_eq!(url, format!("https://steamcommunity.com/comment/Clan/post/{GROUP}/-1/"));
    assert_eq!(fields, [("comment", "Hello".to_string()), ("count", "6".into()), ("sessionid", "abc".into()), ("feature2", "-1".into())]);
    assert!(group_comment_form(ME, "abc", "Hello").is_err());
    assert_eq!(comment_answer(r#"{"success":true,"comments_html":""}"#), Ok(()));
    assert_eq!(comment_answer(r#"{"success":false,"error":"The settings on this account do not allow you to add comments."}"#).unwrap_err(), "The settings on this account do not allow you to add comments.");
    assert_eq!(comment_answer("").unwrap_err(), UNSURE);
}

#[test]
fn builds_and_reads_joining_and_leaving() {
    let (url, fields) = join_form("nightowls", "abc").unwrap();
    assert_eq!((url.as_str(), fields), ("https://steamcommunity.com/groups/nightowls", vec![("action", "join".to_string()), ("sessionID", "abc".to_string())]));
    assert_eq!(join_form(&GROUP.to_string(), "abc").unwrap().0, format!("https://steamcommunity.com/gid/{GROUP}"));
    assert_eq!(join_form("1337", "abc").unwrap().0, "https://steamcommunity.com/groups/1337");
    assert!(join_form("../evil", "abc").is_err());
    let (asked, page) = ("https://steamcommunity.com/groups/nightowls", "<div class=\"grouppage_header_name\">A group</div>");
    for (from, body, answer) in [
        (asked, page, Ok(())),
        ("https://steamcommunity.com/groups/NightOwls/?l=french", page, Ok(())),
        // Another page, and none of a group.
        ("https://steamcommunity.com/groups/others", page, Err(PLACE[1].to_string())),
        (asked, "<html>sign in</html>", Err(PLACE[1].to_string())),
    ] {
        assert_eq!(join_answer(asked, from, body), answer, "{from}");
    }
    let error = r#"<div class="error_ctn"><div id="message"><h1>Sorry!</h1><p class="sectionText">An error was encountered:<br><br></p>
		<h3>You&#39;ve joined too many groups.</h3></div></div>"#;
    assert_eq!(join_answer(asked, asked, error).unwrap_err(), "You've joined too many groups.");

    let (url, fields) = leave_form(ME, "abc", GROUP).unwrap();
    assert_eq!(url, format!("https://steamcommunity.com/profiles/{ME}/friends/action"));
    assert_eq!(fields, [("sessionid", "abc".to_string()), ("steamid", ME.to_string()), ("ajax", "1".into()), ("action", "leave_group".into()), ("steamids[]", GROUP.to_string())]);
    // Nobody leaves a person, and nobody who is signed out leaves at all.
    assert!(leave_form(ME, "abc", ME).is_err() && leave_form(0, "abc", GROUP).is_err());
    assert_eq!(leave_answer(r#"{"success":1,"rgCounts":{"cGroups":0}}"#), Ok(()));
    assert!(leave_answer(r#"{"success":2}"#).is_err() && leave_answer("<html></html>").is_err());
}

#[tokio::test]
async fn a_form_that_never_left_is_told_from_one_without_an_answer() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let web = Web::anonymous();
    let free = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let at = free.local_addr().unwrap();
    let form: Form = (format!("http://{at}/"), vec![("comment", "Hello".into())]);
    let server = tokio::spawn(async move {
        async fn read(from: &mut tokio::net::TcpStream) -> String {
            let mut got = Vec::new();
            while !got.ends_with(b"comment=Hello") {
                assert!(from.read_buf(&mut got).await.unwrap() > 0);
            }
            String::from_utf8(got).unwrap()
        }
        // Takes the form and hangs up. The next one is refused, with an error as its status.
        let asked = read(&mut free.accept().await.unwrap().0).await;
        let (mut second, _) = free.accept().await.unwrap();
        read(&mut second).await;
        let body = r#"{"success":15,"error":"Closed"}"#;
        second.write_all(format!("HTTP/1.1 403 Forbidden\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes()).await.unwrap();
        asked
    });
    assert_eq!(send(&web, &form, COMMUNITY, WRITTEN).await.unwrap_err(), UNSURE);
    assert_eq!(comment_answer(&send(&web, &form, COMMUNITY, WRITTEN).await.unwrap().1).unwrap_err(), "Closed");
    assert!(server.await.unwrap().to_lowercase().contains("referer: https://steamcommunity.com"));
    assert_eq!(send(&web, &form, COMMUNITY, WRITTEN).await.unwrap_err(), NOT_SENT);
    // Nobody speaks of a post when it was about a group.
    assert_eq!(send_join(&web, &form).await.unwrap_err(), PLACE[0]);
}

#[tokio::test]
async fn a_form_that_a_redirect_swallowed_is_no_yes() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let at = listener.local_addr().unwrap();
    tokio::spawn(async move {
        loop {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut got = Vec::new();
            while !got.windows(4).any(|w| w == b"\r\n\r\n") {
                assert!(stream.read_buf(&mut got).await.unwrap() > 0);
            }
            let first = String::from_utf8_lossy(&got).lines().next().unwrap().to_owned();
            let to = match first.split_whitespace().take(2).collect::<Vec<_>>()[..] {
                ["POST", "/gid/7"] => Some("/groups/1337"),
                // Back to the page that the form was on, now without the form.
                ["POST", "/groups/1337"] => Some("/groups/1337"),
                ["POST", "/groups/out"] => Some("/login/home/?goto=groups%2Fout"),
                _ => None,
            };
            let page = "<div class=\"grouppage_header_name\">1337</div>";
            let answer = match to {
                Some(to) => format!("HTTP/1.1 302 Found\r\nLocation: {to}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"),
                None => format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{page}", page.len()),
            };
            stream.write_all(answer.as_bytes()).await.unwrap();
        }
    });
    let web = Web::anonymous();
    for (path, answer) in [("gid/7", Err(PLACE[1].to_string())), ("groups/1337", Ok(())), ("groups/out", Err(super::SIGNED_OUT.to_string()))] {
        assert_eq!(send_join(&web, &(format!("http://{at}/{path}"), vec![("action", "join".into())])).await, answer, "{path}");
    }
}
