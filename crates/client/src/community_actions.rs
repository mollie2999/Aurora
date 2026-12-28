//! What an account does in the community without Steam's website: joining and
//! leaving groups, answering an invitation to one, a new discussion and an
//! answer in one.
//!
//! The requests are those that Steam's own pages send (the join form of a
//! group, `leave_group` of friends.js, `createtopic` of forums.js, `post` of a
//! comment thread) and the call that its client makes for an invitation. Plain
//! functions build and read them, so that the tests need no account.

use crate::hub::{between, decode, element, group_path, strip_tags};
use crate::market::{Web, validate_steam_url};
use model::{AppId, SteamId};
use net::Connection;
use serde_json::Value;

const COMMUNITY: &str = "https://steamcommunity.com";
/// A form was sent and its answer is lost, or is none: it may have arrived.
pub const UNSURE: &str = "Steam didn't answer. Check whether it was posted before you send it again.";
const NOT_SENT: &str = "Steam can't be reached. Nothing was posted.";
const SIGNED_OUT: &str = "Steam has signed you out of its website. Try again in a moment.";

/// What there is to say about a form that never left, and about one that may have arrived.
type Lost = [&'static str; 2];
const WRITTEN: Lost = [NOT_SENT, UNSURE];
/// The same for joining and leaving a group.
const PLACE: Lost = ["Steam can't be reached. Your groups have not changed.", "Steam didn't answer. Look at your groups before you try again."];

/// The address of a form and its fields.
type Form = (String, Vec<(&'static str, String)>);

/// Where the account stands with a group (Steam's EClanRelationship, which
/// comes with the friends list).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ClanRelationship {
    #[default]
    None,
    Blocked,
    Invited,
    Member,
    Kicked,
    KickAcknowledged,
    PendingApproval,
    RequestDenied,
    Other(u32),
}

impl ClanRelationship {
    pub fn from_u32(v: u32) -> Self {
        match v {
            0 => Self::None,
            1 => Self::Blocked,
            2 => Self::Invited,
            3 => Self::Member,
            4 => Self::Kicked,
            5 => Self::KickAcknowledged,
            6 => Self::PendingApproval,
            7 => Self::RequestDenied,
            other => Self::Other(other),
        }
    }
}

/// The id of a group (account type 7), as opposed to a person's.
pub fn is_clan(id: SteamId) -> bool {
    (id >> 52) & 0xF == 7
}

pub(crate) const NO_GROUP: &str = "This isn't a Steam group";

/// `CClan_RespondToClanInvite_Request`, from the field table in the interface
/// files of the Steam client.
#[derive(Clone, PartialEq, prost::Message)]
struct RespondToClanInvite {
    #[prost(fixed64, optional, tag = "1")]
    steamid: Option<u64>,
    #[prost(bool, optional, tag = "2")]
    accept: Option<bool>,
}

#[derive(Clone, PartialEq, prost::Message)]
struct NothingSaid {}

/// Accept or ignore an invitation. Steam's list of groups changes afterwards.
pub(crate) async fn answer_invite(conn: &Connection, group: SteamId, accept: bool) -> Result<(), String> {
    if !is_clan(group) {
        return Err(NO_GROUP.into());
    }
    let ask = RespondToClanInvite { steamid: Some(group), accept: Some(accept) };
    let why = if accept { "The group invitation could not be accepted." } else { "The group invitation could not be ignored." };
    conn.call::<_, NothingSaid>("Clan.RespondToClanInvite#1", &ask).await.map(|_| ()).map_err(|e| {
        tracing::warn!("invitation to group {group}: {e}");
        why.to_string()
    })
}

/// The chat of a group. Steam makes one when there is none yet, as for its own client.
pub(crate) async fn chat_of(conn: &Connection, group: SteamId) -> Result<model::GroupChatId, String> {
    let ask = proto::CClanChatRoomsGetClanChatRoomInfoRequest { steamid: Some(group), autocreate: Some(true) };
    let answer = conn.call::<_, proto::CClanChatRoomsGetClanChatRoomInfoResponse>("ClanChatRooms.GetClanChatRoomInfo#1", &ask).await;
    let id = answer.map_err(|e| format!("Couldn't join group chat: {e}"))?.chat_group_summary.map_or(0, |s| s.chat_group_id());
    Some(id).filter(|id| *id != 0).ok_or_else(|| "This group has no chat.".into())
}

/// The answer to a form, and the address it came from in the end. Steam says why
/// it refuses something in the body of its error answers too, so their status
/// does not count here.
async fn send(web: &Web, (url, fields): &Form, referer: &str, [not_sent, unsure]: Lost) -> Result<(String, String), String> {
    let ask = web.http.post(url).header("Referer", referer).form(fields);
    let answer = ask.send().await.map_err(|e| if e.is_connect() { not_sent } else { unsure })?;
    // Whoever is signed out is sent to the page for signing in, without the form.
    if answer.url().path().starts_with("/login") {
        return Err(SIGNED_OUT.into());
    }
    let from = answer.url().to_string();
    Ok((from, answer.text().await.map_err(|_| unsure)?))
}

/// `address` if it is one of the community, or else its front page.
fn referer(address: &str) -> &str {
    if validate_steam_url(address, "steamcommunity.com").is_ok() { address } else { COMMUNITY }
}

fn is_number(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

/// What Steam wrote into its answer, or what its number for the failure means.
fn refusal(v: &Value) -> String {
    if let Some(e) = v.get("error").and_then(|e| e.as_str()).map(strip_tags).filter(|e| !e.is_empty()) {
        return e;
    }
    match v.get("success").and_then(|s| s.as_i64()) {
        Some(15) => "You can't write in this place.".into(),
        Some(16) => UNSURE.into(),
        Some(17) => "You are banned from this place.".into(),
        Some(21) => SIGNED_OUT.into(),
        Some(25 | 84) => "You are posting too often. Wait a little and try again.".into(),
        Some(code) => format!("Steam refused it (error {code})"),
        None => UNSURE.into(),
    }
}

fn taken(v: &Value) -> bool {
    v.get("success").is_some_and(|s| s.as_bool() == Some(true) || s.as_i64() == Some(1))
}

// ---------- groups ----------

/// The form on a group's page. It joins an open group and asks the officers of
/// another one: Steam decides which.
fn join_form(key: &str, session_id: &str) -> Result<Form, String> {
    let path = group_path(key).ok_or(NO_GROUP)?;
    Ok((format!("{COMMUNITY}/{path}"), vec![("action", "join".into()), ("sessionID", session_id.into())]))
}

/// The answer is a page. Steam's page for errors says why not, and that of the
/// group is a yes. A redirect to another page loses the form.
fn join_answer(asked: &str, from: &str, body: &str) -> Result<(), String> {
    let Some(at) = body.find("class=\"error_ctn\"") else {
        let page = |url: &str| url.split(['?', '#']).next().unwrap_or_default().trim_end_matches('/').to_ascii_lowercase();
        let yes = page(asked) == page(from) && body.contains("class=\"grouppage_header_name\"");
        return if yes { Ok(()) } else { Err(PLACE[1].into()) };
    };
    let message = ["<h3>", "class=\"sectionText\">", "<p>"].iter().find_map(|open| {
        let text = &body[at..][body[at..].find(open)? + open.len()..];
        Some(decode(text.split('<').next()?.trim())).filter(|m| !m.is_empty())
    });
    Err(message.unwrap_or_else(|| "Steam didn't let you join this group".into()))
}

pub(crate) async fn join(web: &Web, key: &str) -> Result<(), String> {
    send_join(web, &join_form(key, &web.session_id)?).await
}

async fn send_join(web: &Web, form: &Form) -> Result<(), String> {
    let (from, body) = send(web, form, &form.0, PLACE).await?;
    join_answer(&form.0, &from, &body)
}

/// What Steam's list of your groups sends for "Leave Group".
fn leave_form(me: SteamId, session_id: &str, group: SteamId) -> Result<Form, String> {
    if me == 0 || !is_clan(group) {
        return Err(NO_GROUP.into());
    }
    let fields = vec![("sessionid", session_id.into()), ("steamid", me.to_string()), ("ajax", "1".into()), ("action", "leave_group".into()), ("steamids[]", group.to_string())];
    Ok((format!("{COMMUNITY}/profiles/{me}/friends/action"), fields))
}

pub(crate) async fn leave(web: &Web, me: SteamId, group: SteamId) -> Result<(), String> {
    let form = leave_form(me, &web.session_id, group)?;
    leave_answer(&send(web, &form, &format!("{COMMUNITY}/profiles/{me}/groups/"), PLACE).await?.1)
}

fn leave_answer(body: &str) -> Result<(), String> {
    serde_json::from_str::<Value>(body).ok().filter(taken).map(|_| ()).ok_or_else(|| "Steam didn't let you leave this group".into())
}

// ---------- comments and answers ----------

/// Where an answer to a discussion goes, as the page of the discussion says.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReplyTarget {
    pub owner: String,
    pub feature: String,
    pub topic: String,
    pub extended_data: String,
    pub page_size: u32,
}

/// The target from the page's `InitializeCommentThread( "ForumTopic", …, {…}`.
pub(crate) fn reply_target(body: &str) -> Option<ReplyTarget> {
    let rest = &body[body.find("InitializeCommentThread(")?..];
    let v = serde_json::Deserializer::from_str(&rest[rest.find('{')?..]).into_iter::<Value>().next()?.ok()?;
    let text = |k: &str| v.get(k).and_then(|x| x.as_str().map(str::to_string).or_else(|| x.as_u64().map(|n| n.to_string()))).unwrap_or_default();
    let t = ReplyTarget { owner: text("owner"), feature: text("feature"), topic: text("feature2"), extended_data: text("extended_data"), page_size: v.get("pagesize").and_then(|n| n.as_u64()).unwrap_or(15) as u32 };
    (is_number(&t.owner) && is_number(&t.feature) && is_number(&t.topic)).then_some(t)
}

fn reply_form(t: &ReplyTarget, session_id: &str, text: &str) -> Result<Form, String> {
    if !is_number(&t.owner) || !is_number(&t.feature) || !is_number(&t.topic) {
        return Err("This discussion can't be answered here.".into());
    }
    let fields = vec![
        ("comment", written(text)?),
        ("count", t.page_size.max(1).to_string()),
        ("sessionid", session_id.into()),
        ("extended_data", t.extended_data.clone()),
        ("feature2", t.topic.clone()),
        ("oldestfirst", "true".into()),
        ("include_raw", "true".into()),
    ];
    Ok((format!("{COMMUNITY}/comment/ForumTopic/post/{}/{}/", t.owner, t.feature), fields))
}

/// `text` without the blanks around it, if there is any.
fn written(text: &str) -> Result<String, String> {
    Some(text.trim()).filter(|t| !t.is_empty()).map(String::from).ok_or_else(|| "Write something first.".into())
}

fn comment_answer(body: &str) -> Result<(), String> {
    let v: Value = serde_json::from_str(body).map_err(|_| UNSURE)?;
    if taken(&v) { Ok(()) } else { Err(refusal(&v)) }
}

/// Answer a discussion, under the name of the account and for everybody to read.
pub(crate) async fn reply(web: &Web, thread_url: &str, target: &ReplyTarget, text: &str) -> Result<(), String> {
    comment_answer(&send(web, &reply_form(target, &web.session_id, text)?, referer(thread_url), WRITTEN).await?.1)
}

fn group_comment_form(group: SteamId, session_id: &str, text: &str) -> Result<Form, String> {
    if !is_clan(group) {
        return Err(NO_GROUP.into());
    }
    let fields = vec![("comment", written(text)?), ("count", model::COMMENTS_PER_PAGE.to_string()), ("sessionid", session_id.into()), ("feature2", "-1".into())];
    Ok((format!("{COMMUNITY}/comment/Clan/post/{group}/-1/"), fields))
}

/// Write a comment on the page of a group.
pub(crate) async fn group_comment(web: &Web, group: SteamId, text: &str) -> Result<(), String> {
    comment_answer(&send(web, &group_comment_form(group, &web.session_id, text)?, &format!("{COMMUNITY}/gid/{group}"), WRITTEN).await?.1)
}

// ---------- a new discussion ----------

/// One of the forums that a new discussion can go into.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Subforum {
    /// Steam's value for it, `General_0`.
    pub value: String,
    pub name: String,
    pub selected: bool,
}

/// What the page of a forum says about starting a discussion in it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct NewTopicForm {
    pub owner: String,
    pub forum_type: String,
    pub feature: String,
    /// The forums of a game send its id along.
    pub app_id: Option<AppId>,
    pub forum_url: String,
    pub can_post: bool,
    pub banned: bool,
    /// The form was on the page. It is not when nobody is signed in.
    pub has_form: bool,
    pub subforums: Vec<Subforum>,
}

impl NewTopicForm {
    /// The forum chosen at first: that of the page.
    pub fn default_subforum(&self) -> Option<&Subforum> {
        self.subforums.iter().find(|s| s.selected).or_else(|| self.subforums.first())
    }
}

/// The page's `InitializeForum( "name", {…}, 'url' )` and its form.
pub fn parse_new_topic(body: &str) -> Option<NewTopicForm> {
    let rest = &body[body.find("InitializeForum(")?..];
    let v = serde_json::Deserializer::from_str(&rest[rest.find('{')?..]).into_iter::<Value>().next()?.ok()?;
    let text = |k: &str| match v.get(k) {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    };
    let may = |k: &str| v.get("permissions").and_then(|p| p.get(k)).is_some_and(|f| f.as_i64() == Some(1) || f.as_bool() == Some(true));
    let mut form = NewTopicForm {
        owner: text("owner"),
        forum_type: text("type"),
        feature: text("feature"),
        app_id: v.get("appid").and_then(|a| a.as_u64()).filter(|a| *a != 0).map(|a| a as AppId),
        forum_url: text("forum_url"),
        can_post: may("can_post"),
        banned: may("is_banned"),
        ..Default::default()
    };
    if form.owner.is_empty() || form.forum_type.is_empty() {
        return None;
    }
    if let Some(html) = between(body, "_newtopic_form\"", "</form>") {
        form.has_form = html.contains("name=\"topic\"") && html.contains("name=\"text\"");
        form.subforums = subforums(html);
    }
    Some(form)
}

/// The choices of "Post in:": a list, or round buttons when there are few.
fn subforums(html: &str) -> Vec<Subforum> {
    let chosen = |tag: &str, word: &str| tag.split_whitespace().any(|w| w.split('=').next() == Some(word));
    let value = |tag: &str| between(tag, "value=\"", "\"").map(decode);
    if let Some(list) = html.find("name=\"subforum\"").and_then(|at| html[at..].split_once("<option")).filter(|(before, _)| !before.contains("</select>")) {
        let options = list.1.split("</select>").next().unwrap_or_default().split("<option");
        return options
            .filter_map(|option| {
                let (tag, name) = option.split_once('>')?;
                Some(Subforum { value: value(tag)?, name: strip_tags(name.split("</option").next()?), selected: chosen(tag, "selected") })
            })
            .collect();
    }
    html.split("class=\"subforum_radio_ctn")
        .skip(1)
        .filter_map(|block| {
            let tag = between(block, "<input", ">")?;
            Some(Subforum { value: value(tag)?, name: element(block, "<div class=\"subforum_radio_name").or_else(|| element(block, "<span class=\"subforum_radio_name")).map(strip_tags)?, selected: chosen(tag, "checked") })
        })
        .collect()
}

/// The form for a new discussion, or why it can't be sent. The interface asks
/// too, before it sends anything.
pub fn new_topic_form(form: &NewTopicForm, session_id: &str, subject: &str, text: &str, subforum: Option<&str>) -> Result<Form, String> {
    if !form.has_form {
        return Err("Sign in to start a discussion.".into());
    }
    if form.banned {
        return Err("You are banned from this place.".into());
    }
    if !form.can_post {
        return Err("You can't write in this place.".into());
    }
    let subject = Some(subject.trim()).filter(|s| !s.is_empty()).ok_or("Give your discussion a title.")?;
    let text = written(text)?;
    let word = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric());
    let nowhere = "This forum can't be written in here.";
    if !is_number(&form.owner) || !word(&form.forum_type) || !(form.feature.is_empty() || is_number(&form.feature)) {
        return Err(nowhere.into());
    }
    let chosen = match subforum {
        Some(value) => Some(form.subforums.iter().find(|s| s.value == value).ok_or(nowhere)?),
        None => form.default_subforum(),
    };
    let mut url = format!("{COMMUNITY}/forum/{}/{}/createtopic/", form.owner, form.forum_type);
    if !form.feature.is_empty() {
        url.push_str(&form.feature);
        url.push('/');
    }
    let mut fields = vec![("sessionid", session_id.to_string())];
    fields.extend(form.app_id.map(|app| ("appid", app.to_string())));
    fields.extend([("topic", subject.to_string()), ("text", text)]);
    fields.extend(chosen.map(|s| ("subforum", s.value.clone())));
    Ok((url, fields))
}

/// The address of the new discussion, or why there is none.
fn topic_answer(body: &str) -> Result<String, String> {
    let v: Value = serde_json::from_str(body).map_err(|_| UNSURE)?;
    match v.get("topic_url").and_then(|u| u.as_str()) {
        Some(url) if validate_steam_url(url, "steamcommunity.com").is_ok() => Ok(url.to_string()),
        Some(_) => Err(UNSURE.into()),
        // Steam's page takes an answer without an address for a failure as well.
        None if taken(&v) => Err(UNSURE.into()),
        None => Err(refusal(&v)),
    }
}

/// Start a discussion. Answers with its address.
pub(crate) async fn new_topic(web: &Web, form: &NewTopicForm, subject: &str, text: &str, subforum: Option<&str>) -> Result<String, String> {
    topic_answer(&send(web, &new_topic_form(form, &web.session_id, subject, text, subforum)?, referer(&form.forum_url), WRITTEN).await?.1)
}

#[cfg(test)]
mod tests;
