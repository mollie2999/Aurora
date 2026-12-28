//! A Steam group: who it is, how many are around, its announcements, its
//! members and what people write about it, and the account's place in it. The
//! Steam interface draws the same in its own form (`steam/hub_group.rs`).

use crate::bigpicture::system::local_time;
use super::{GroupTab, HubView, Io, View, columns, compose, error, pager, rich};
use client::community_actions::ClanRelationship as Clan;
use client::hub::{self, Group, Join, Member, Request};
use client::{Command, State};
use egui::{Align, CornerRadius, Layout, Rect, Sense, Ui, vec2};
use extensions::Action;
use i18n::t;
use model::{Relationship, SteamId, art};
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use ui::widgets::EditMenu;
use ui::{Theme, icons, widgets as w};

/// As many as Steam's page of the comments has.
pub(super) const COMMENTS: u32 = 50;

/// Lists of groups that are looked through page by page.
#[derive(Default)]
pub(super) struct Lists {
    /// How many times more announcements were asked for.
    pub posts: HashMap<SteamId, u32>,
    pub members: HashMap<String, Search>,
    /// The month whose events are looked at, and one of its days.
    pub month: HashMap<String, (i64, u32, Option<u32>)>,
    /// The group that is asked about before it is left.
    pub leave: Option<SteamId>,
}

/// The members of a group: what is typed, what was searched for, the page.
#[derive(Default)]
pub(super) struct Search {
    pub typed: String,
    pub sent: String,
    pub page: u32,
}

impl HubView {
    /// The group of a page. It is asked for when it is not here yet.
    pub(super) fn group<'a>(&mut self, io: &mut Io<'a>, key: &str) -> Option<&'a Result<Group, String>> {
        let state = io.state;
        let request = || Request::Group { key: key.to_owned(), language: i18n::language().steam_name().to_owned() };
        self.ask(io, format!("group:{key}"), state.hub.groups.contains_key(key), request);
        state.hub.groups.get(key)
    }

    /// The announcements loaded so far, and whether there can be more.
    pub(super) fn group_posts<'a>(&mut self, io: &mut Io<'a>, g: &Group) -> (Vec<&'a hub::GroupPost>, Next) {
        let (state, mut out) = (io.state, Vec::new());
        for i in 0..=self.groups.posts.get(&g.id).copied().unwrap_or(0) {
            let offset = i * hub::POSTS;
            let have = state.hub.group_posts.contains_key(&(g.id, offset));
            let request = || Request::GroupPosts { group: g.id, url: g.url.clone(), offset, language: i18n::language().steam_name().to_owned() };
            self.ask(io, format!("group-posts:{}@{offset}", g.id), have, request);
            match state.hub.group_posts.get(&(g.id, offset)) {
                None => return (out, Next::Loading),
                Some(Err(e)) => return (out, Next::Failed(e.clone(), offset)),
                Some(Ok(list)) if list.is_empty() => return (out, Next::End),
                Some(Ok(list)) => out.extend(list),
            }
        }
        (out, Next::More)
    }

    /// The month that is looked at, this one at first, and what the group has in it.
    pub(super) fn group_events<'a>(&mut self, io: &mut Io<'a>, key: &str) -> ((i64, u32, Option<u32>), Option<&'a Result<hub::Events, String>>) {
        let state = io.state;
        let (year, month, _) = today();
        let at = *self.groups.month.entry(key.to_owned()).or_insert((year, month, None));
        let name = hub::events_key(key, at.0, at.1);
        let request = || Request::GroupEvents { key: key.to_owned(), year: at.0, month: at.1, language: i18n::language().steam_name().to_owned() };
        self.ask(io, format!("events:{name}"), state.hub.group_events.contains_key(&name), request);
        (at, state.hub.group_events.get(&name))
    }

    /// The page of the members that is looked at.
    pub(super) fn group_members<'a>(&mut self, io: &mut Io<'a>, key: &str) -> Option<&'a Result<hub::Members, String>> {
        let state = io.state;
        let search = self.groups.members.entry(key.to_owned()).or_default();
        let (page, words) = (search.page.max(1), search.sent.clone());
        let at = hub::members_key(key, page, &words);
        let request = || Request::GroupMembers { key: key.to_owned(), page, search: words, language: i18n::language().steam_name().to_owned() };
        self.ask(io, format!("members:{at}"), state.hub.group_members.contains_key(&at), request);
        state.hub.group_members.get(&at)
    }

    /// The comments that are looked at, `count` of them from the one in `pages` on.
    pub(super) fn group_comments<'a>(&mut self, ctx: &egui::Context, io: &mut Io<'a>, group: SteamId, count: u32) -> (u32, Option<&'a Result<model::Comments, String>>) {
        let (state, to) = (io.state, hub::comments_key(group));
        // After a comment was written the first page has it.
        if self.posted(ctx, io, &to).is_some() {
            self.pages.remove(&to);
        }
        let start = self.pages.get(&to).copied().unwrap_or(0) / count * count;
        self.ask(io, format!("{to}@{start}+{count}"), state.hub.group_comments.contains_key(&(group, start, count)), || Request::GroupComments { group, start, count });
        (start, state.hub.group_comments.get(&(group, start, count)))
    }

    /// The question before a group is left, or a request to join is taken back.
    pub(super) fn leave_question(&mut self, ui: &Ui, t: &Theme, io: &mut Io, g: &Group) {
        if self.groups.leave != Some(g.id) {
            return;
        }
        let (mut leave, mut stay) = (false, false);
        let pending = place(io.state, g.id) == Clan::PendingApproval;
        let modal = w::modal(ui.ctx(), egui::Id::unique(("leave-group", g.id))).show(ui.ctx(), |ui| {
            ui.set_width(380.0);
            ui.add(egui::Label::new(w::text_bold(&g.name, 18.0, t.text)).wrap());
            ui.add_space(8.0);
            let words = if pending { t!("Take back your request to join?") } else { t!("Leave this group now?") };
            ui.add(egui::Label::new(w::text(words, 14.0, t.text_dim)).wrap());
            ui.add_space(16.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                stay = w::button(ui, t, None, t!("Cancel"), w::Kind::Secondary, w::Size::Md).clicked();
                let label = if pending { t!("Yes") } else { t!("Leave Group|steam") };
                leave = w::button(ui, t, None, label, w::Kind::Primary, w::Size::Md).clicked();
            });
        });
        if leave {
            change(io, g.id, Request::LeaveGroup { group: g.id });
        }
        if leave || stay || modal.should_close() {
            self.groups.leave = None;
        }
    }
}

/// The day on the clock of this computer.
pub(super) fn today() -> (i64, u32, u32) {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    ui::calendar_date(local_time(now))
}

/// The month before or after another one.
pub(super) fn month_beside((year, month): (i64, u32), later: bool) -> (i64, u32) {
    match (month, later) {
        (12, true) => (year + 1, 1),
        (1, false) => (year - 1, 12),
        (m, true) => (year, m + 1),
        (m, false) => (year, m - 1),
    }
}

/// The day of this month an event is on, on the clock of this computer. The
/// list of a month follows the clock of Steam's website, so its last evening
/// can be the first day of the next month here.
pub(super) fn day_in(event: &hub::EventLine, (year, month): (i64, u32)) -> Option<u32> {
    let (y, m, day) = ui::calendar_date(local_time(event.time));
    ((y, m) == (year, month)).then_some(day)
}

/// Draw something of a long list, or leave the room it took when it is far out
/// of view: the texts of a hundred announcements take longer than a frame has.
/// What is next to the view is drawn, so that the keyboard finds it.
pub(super) fn in_view(ui: &mut Ui, name: &str, add: impl FnOnce(&mut Ui)) {
    ui.push_id(name, |ui| {
        let (id, wide, from) = (ui.scope_id().with("room"), ui.available_width(), ui.cursor().min);
        let near = ui.clip_rect().expand(ui.clip_rect().height());
        let room = ui.data(|d| d.get_temp::<egui::Vec2>(id)).filter(|room| room.x == wide && !near.intersects(Rect::from_min_size(from, *room)));
        if let Some(room) = room {
            ui.allocate_space(room);
            return;
        }
        add(ui);
        let high = ui.min_rect().height();
        ui.data_mut(|d| d.insert_temp(id, vec2(wide, high)));
    });
}

/// What comes after the announcements that are here.
pub(super) enum Next {
    More,
    Loading,
    End,
    Failed(String, u32),
}

// ---------- the account's place ----------

/// Where the account stands with a group.
pub fn place(state: &State, group: SteamId) -> Clan {
    state.clans.get(&group).copied().unwrap_or_default()
}

/// The friends among the first members of a group.
pub(super) fn friends_in(state: &State, g: &Group) -> Vec<SteamId> {
    g.member_ids.iter().copied().filter(|id| state.friends.get(id) == Some(&Relationship::Friend)).collect()
}

/// The groups that invite the account, by their id: a name that comes later
/// moves no row.
pub fn invitations(state: &State) -> Vec<SteamId> {
    let mut list: Vec<SteamId> = state.clans.iter().filter(|(_, r)| **r == Clan::Invited).map(|(id, _)| *id).collect();
    list.sort_unstable();
    list
}

/// The name of a group that invites the account, or what stands there until it is known.
pub fn name_of(state: &State, group: SteamId) -> String {
    let name = state.persona(group).name;
    if name.is_empty() { t!("Steam group").into() } else { name }
}

/// After a change other buttons and other rows stand where the pointer is. For
/// this long they take no click, or a double click would press them as well.
const SETTLING: Duration = Duration::from_secs(1);

/// How much of that time is left.
pub fn settling(state: &State) -> Option<Duration> {
    SETTLING.checked_sub(state.clans_changed?.elapsed())
}

/// A change of that place, from the click until Steam's list shows it.
struct Change {
    /// Whose place it is.
    account: SteamId,
    from: Clan,
    /// How many answers there were before.
    answers: u32,
    since: Instant,
    /// Steam said yes. Its list is still to come.
    taken: Option<Instant>,
}

/// All windows share them: a group can be on its page and in the friends list.
static CHANGES: Mutex<Vec<(SteamId, Change)>> = Mutex::new(Vec::new());

/// How long the list may take after Steam's answer, and that answer itself.
const LIST: Duration = Duration::from_secs(12);
const ANSWER: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Wait {
    On,
    /// The list shows it, or Steam refused. The refusal is told elsewhere.
    Over,
    /// Neither came.
    Lost(&'static str),
}

fn settle(change: &mut Change, now: Clan, answer: Option<&(u32, Result<(), String>)>) -> Wait {
    if now != change.from {
        return Wait::Over;
    }
    if let Some((n, result)) = answer.filter(|(n, _)| *n > change.answers) {
        change.answers = *n;
        match result {
            Ok(()) => change.taken = Some(Instant::now()),
            Err(_) => return Wait::Over,
        }
    }
    match change.taken {
        Some(at) if at.elapsed() > LIST => Wait::Lost("Steam took it, but your list of groups has not changed yet. Look again in a moment."),
        None if change.since.elapsed() > ANSWER => Wait::Lost("Steam didn't answer. Try again."),
        _ => Wait::On,
    }
}

/// The command for a change, unless one is on its way for this group or the
/// buttons have just moved. Leaving comes out of a question, which does not move.
pub fn change_place(state: &State, group: SteamId, request: Request) -> Option<Command> {
    let mut changes = CHANGES.lock().unwrap();
    let moved = settling(state).is_some() && !matches!(request, Request::LeaveGroup { .. });
    if moved || changes.iter().any(|(id, c)| *id == group && c.account == state.steam_id) {
        return None;
    }
    let answers = state.hub.group_changed.get(&group).map_or(0, |(n, _)| *n);
    changes.push((group, Change { account: state.steam_id, from: place(state, group), answers, since: Instant::now(), taken: None }));
    Some(Command::Hub(request))
}

pub(super) fn change(io: &mut Io, group: SteamId, request: Request) {
    if let Some(command) = change_place(io.state, group, request) {
        io.send(command);
    }
}

/// Whether the buttons have to wait, and what there is to say when nothing came of a change.
pub fn changing(ctx: &egui::Context, state: &State, group: SteamId) -> (bool, Option<&'static str>) {
    let left = settling(state);
    left.into_iter().for_each(|left| ctx.request_repaint_after(left));
    let mut changes = CHANGES.lock().unwrap();
    let Some(at) = changes.iter().position(|(id, c)| *id == group && c.account == state.steam_id) else { return (left.is_some(), None) };
    match settle(&mut changes[at].1, place(state, group), state.hub.group_changed.get(&group)) {
        Wait::On => {
            ctx.request_repaint_after(Duration::from_millis(500));
            (true, None)
        }
        wait => {
            changes.remove(at);
            (left.is_some(), if let Wait::Lost(why) = wait { Some(why) } else { None })
        }
    }
}

/// What can be done from where the account stands.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Step {
    Join(String),
    /// Accept or ignore.
    Answer,
    Leave,
    /// A request that waits for an officer can be taken back.
    TakeBack,
    /// Nothing, and why.
    None(&'static str),
}

pub(super) fn step(place: Clan, join: &Join) -> Step {
    match (place, join) {
        (Clan::Member, _) => Step::Leave,
        (Clan::Invited, _) => Step::Answer,
        (Clan::PendingApproval, _) => Step::TakeBack,
        (Clan::RequestDenied, _) => Step::None(t!("Your request was declined")),
        (Clan::Kicked | Clan::KickAcknowledged, _) => Step::None(t!("You were removed from this group")),
        (Clan::Blocked, _) => Step::None(t!("You blocked this group")),
        (Clan::None | Clan::Other(_), Join::InviteOnly) => Step::None(t!("Membership by invitation only")),
        (Clan::None | Clan::Other(_), Join::Button(words)) if !words.is_empty() => Step::Join(words.clone()),
        (Clan::None | Clan::Other(_), _) => Step::Join(t!("Join Group|steam").into()),
    }
}

/// The name of a group in the addresses of its pages.
pub(super) fn key_of(g: &Group) -> String {
    hub::group_path(&g.url).filter(|p| p.starts_with("groups/")).map_or_else(|| g.id.to_string(), |_| g.url.to_ascii_lowercase())
}

/// The first forum of a group.
pub(super) fn forum_of(g: &Group) -> View {
    let path = hub::group_path(&key_of(g)).unwrap_or_default();
    View::Forum { app: 0, forum: format!("{path}/discussions/") }
}

/// Go into the chat of a group: the one that is there already, or by asking for it.
pub(super) fn enter_chat(io: &mut Io, g: &Group) {
    let account = g.id as u32;
    match io.state.chat_groups.values().find(|c| c.clan_id == account) {
        Some(chat) => io.actions.push(Action::OpenGroupChat { group_id: chat.id, chat_id: None }),
        None => io.send(Command::JoinClanChat { clan: g.id }),
    }
}

// ---------- the page ----------

pub(super) fn show(hv: &mut HubView, ui: &mut Ui, t: &Theme, io: &mut Io, key: &str, tab: GroupTab) {
    let g = match hv.group(io, key) {
        None => return w::loading(ui, t, t!("Loading…")),
        Some(Err(e)) => {
            if error(ui, t, e) {
                hv.retry(io, Request::Group { key: key.to_owned(), language: io.lang() });
            }
            return;
        }
        Some(Ok(g)) => g,
    };
    ui.add_space(16.0);
    header(hv, ui, t, io, g);
    hv.leave_question(ui, t, io, g);
    ui.add_space(12.0);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(2.0, 4.0);
        for (it, name) in [(GroupTab::Overview, t!("Overview")), (GroupTab::Announcements, t!("Announcements")), (GroupTab::Events, t!("Events|group")), (GroupTab::Members, t!("Members")), (GroupTab::Comments, t!("Comments"))] {
            if w::nav_tab(ui, t, name, it == tab, 34.0).clicked() && it != tab {
                io.go(View::Group { key: key.to_owned(), tab: it });
            }
            if it == GroupTab::Announcements && w::nav_tab(ui, t, t!("Discussions"), false, 34.0).clicked() {
                io.go(forum_of(g));
            }
        }
    });
    ui.add_space(12.0);
    match tab {
        GroupTab::Overview => columns(ui, 300.0, hv, io, |ui, hv, io| about(hv, ui, t, io, g), |ui, _, io| side(ui, t, io, g)),
        GroupTab::Announcements => posts(hv, ui, t, io, g),
        GroupTab::Events => events(hv, ui, t, io, key),
        GroupTab::Members => members(hv, ui, t, io, key),
        GroupTab::Comments => comments(hv, ui, t, io, g),
    }
}

fn header(hv: &mut HubView, ui: &mut Ui, t: &Theme, io: &mut Io, g: &Group) {
    w::card(t).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            let (r, _) = ui.allocate_exact_size(vec2(96.0, 96.0), Sense::hover());
            w::image_or_skeleton(ui, t, r, &g.avatar, t.corner_small());
            ui.add_space(14.0);
            ui.vertical(|ui| {
                ui.set_max_width((ui.available_width() - 260.0).max(160.0));
                ui.spacing_mut().item_spacing.y = 4.0;
                ui.add(egui::Label::new(w::text_bold(&g.name, 24.0, t.text)).wrap());
                if !g.headline.is_empty() && g.headline != g.name {
                    ui.add(egui::Label::new(w::text(&g.headline, 14.0, t.text_dim)).wrap());
                }
                ui.horizontal_wrapped(|ui| {
                    for (n, label, color) in [(g.members, t!("Members"), t.text), (g.in_game, t!("In-Game"), t.in_game), (g.online, t!("Online"), t.online), (g.in_chat, t!("In Chat"), t.text)] {
                        ui.label(w::text_bold(super::files::group(n.into()), 14.0, color));
                        ui.label(w::text(label, 13.0, t.text_dim));
                        ui.add_space(8.0);
                    }
                });
            });
            ui.with_layout(Layout::right_to_left(Align::TOP), |ui| {
                ui.vertical(|ui| {
                    ui.with_layout(Layout::right_to_left(Align::TOP), |ui| membership(hv, ui, t, io, g));
                    if io.state.steam_id != 0 {
                        ui.with_layout(Layout::right_to_left(Align::TOP), |ui| {
                            if w::button(ui, t, Some(icons::CHATS), t!("Enter chat room"), w::Kind::Secondary, w::Size::Sm).clicked() {
                                enter_chat(io, g);
                            }
                        });
                    }
                });
            });
        });
    });
}

/// The buttons for the account's place in the group.
fn membership(hv: &mut HubView, ui: &mut Ui, t: &Theme, io: &mut Io, g: &Group) {
    if io.state.steam_id == 0 {
        return;
    }
    let (waiting, lost) = changing(ui.ctx(), io.state, g.id);
    io.actions.extend(lost.map(|why| Action::Toast(i18n::tr_dyn(why))));
    ui.add_enabled_ui(!waiting, |ui| {
        let button = |ui: &mut Ui, icon: &str, label: &str, kind: w::Kind| w::button(ui, t, Some(icon), label, kind, w::Size::Sm).clicked();
        match step(place(io.state, g.id), &g.join) {
            Step::Join(words) => {
                if button(ui, icons::PLUS, &words, w::Kind::Primary) {
                    change(io, g.id, Request::JoinGroup { group: g.id, key: key_of(g) });
                }
            }
            Step::Answer => {
                for (accept, icon, label, kind) in [(false, icons::X, t!("Ignore"), w::Kind::Ghost), (true, icons::CHECK, t!("Accept"), w::Kind::Primary)] {
                    if button(ui, icon, label, kind) {
                        change(io, g.id, Request::AnswerGroupInvite { group: g.id, accept });
                    }
                }
                ui.label(w::text(t!("You're invited to this group"), 12.5, t.accent));
            }
            Step::Leave => {
                if button(ui, icons::SIGN_OUT, t!("Leave Group|steam"), w::Kind::Secondary) {
                    hv.groups.leave = Some(g.id);
                }
            }
            Step::TakeBack => {
                if button(ui, icons::X, t!("Cancel Request"), w::Kind::Secondary) {
                    hv.groups.leave = Some(g.id);
                }
            }
            Step::None(why) => {
                ui.label(w::text(why, 12.5, t.text_dim));
            }
        }
    });
}

fn about(hv: &mut HubView, ui: &mut Ui, t: &Theme, io: &mut Io, g: &Group) {
    if !g.summary.is_empty() {
        w::card(t).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(w::text_bold(t!("About"), 15.0, t.text));
            ui.add_space(6.0);
            if let Some(click) = rich::show(ui, t, &rich::parse(&g.summary), 14.0) {
                hv.follow(io, click);
            }
        });
        ui.add_space(14.0);
    }
    if !g.topics.is_empty() {
        ui.label(w::text_bold(t!("Popular discussions"), 16.0, t.text));
        ui.add_space(6.0);
        for topic in &g.topics {
            if super::forum::topic_row(ui, t, topic) {
                io.go(View::Thread(topic.url.clone()));
            }
        }
        ui.add_space(14.0);
    }
    if !g.news.is_empty() {
        ui.label(w::text_bold(t!("Recent announcements"), 16.0, t.text));
        ui.add_space(6.0);
        for news in &g.news {
            w::card(t).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.add(egui::Label::new(w::text_bold(&news.title, 17.0, t.text)).wrap());
                ui.label(w::text(&news.about, 12.0, t.text_faint));
                ui.add_space(6.0);
                let words = hub::strip_tags(&news.html);
                let short: String = words.chars().take(320).collect();
                ui.add(egui::Label::new(w::text(if short.len() < words.len() { format!("{short}…") } else { short }, 13.0, t.text_dim)).wrap());
                if w::button(ui, t, None, t!("Read more"), w::Kind::Ghost, w::Size::Sm).clicked() {
                    io.go(View::Group { key: key_of(g), tab: GroupTab::Announcements });
                }
            });
            ui.add_space(8.0);
        }
    }
}

/// What is known about the group, friends in it, and some of its members.
fn side(ui: &mut Ui, t: &Theme, io: &mut Io, g: &Group) {
    for (label, value) in &g.facts {
        ui.horizontal(|ui| {
            ui.label(w::text(label, 13.0, t.text_dim));
            ui.label(w::text(value, 13.0, t.text));
        });
    }
    for (app, name, _) in &g.games {
        if w::button(ui, t, Some(icons::CONTROLLER), name, w::Kind::Ghost, w::Size::Sm).clicked() {
            io.go(View::Hub { app: *app, tab: Default::default() });
        }
    }
    ui.add_space(10.0);
    let friends: Vec<Member> = friends_in(io.state, g).into_iter().map(|id| Member { id, ..Default::default() }).collect();
    for (title, list) in std::iter::once((t!("Friends in this group"), &friends)).chain(g.people.iter().map(|(title, list)| (title.as_str(), list))) {
        if list.is_empty() {
            continue;
        }
        ui.label(w::text_bold(title, 14.0, t.text));
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
            for m in list {
                let persona = io.state.persona(m.id);
                let picture = if m.avatar.is_empty() { art::avatar(persona.avatar_hash.as_deref()) } else { m.avatar.clone() };
                let (rect, resp) = ui.allocate_exact_size(vec2(36.0, 36.0), Sense::click());
                w::image_or_skeleton(ui, t, rect, &picture, t.corner_small());
                if resp.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(persona.display_name()).clicked() {
                    io.go(View::Page("profile".into(), Some(m.id.to_string())));
                }
            }
        });
        ui.add_space(10.0);
    }
}

fn posts(hv: &mut HubView, ui: &mut Ui, t: &Theme, io: &mut Io, g: &Group) {
    let (list, next) = hv.group_posts(io, g);
    for post in &list {
        in_view(ui, &post.url, |ui| _ = w::card(t).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.add(egui::Label::new(w::text_bold(&post.title, 18.0, t.text)).wrap());
            ui.label(w::text(ui::date(post.time), 12.0, t.text_faint));
            ui.add_space(8.0);
            if let Some(click) = rich::show(ui, t, &rich::parse(&post.body), 14.0) {
                hv.follow(io, click);
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.label(w::text(format!("{}  {}", icons::THUMBS_UP, post.likes), 12.5, t.text_dim));
                let label = t!("{n} comments", n = post.comments);
                if w::button(ui, t, Some(icons::CHAT), &label, w::Kind::Ghost, w::Size::Sm).clicked() {
                    talk_about(io, post);
                }
            });
        }));
        ui.add_space(10.0);
    }
    match next {
        Next::Loading => w::loading(ui, t, t!("Loading…")),
        Next::End if list.is_empty() => w::empty(ui, t, super::NEWSPAPER, t!("No announcements yet"), ""),
        Next::End => {}
        Next::Failed(e, offset) => {
            if error(ui, t, &e) {
                hv.retry(io, Request::GroupPosts { group: g.id, url: g.url.clone(), offset, language: io.lang() });
            }
        }
        Next::More => {
            if w::button(ui, t, None, t!("Show more"), w::Kind::Secondary, w::Size::Md).clicked() {
                *hv.groups.posts.entry(g.id).or_default() += 1;
            }
        }
    }
}

/// The comments of an announcement are a discussion of their own. Old ones have
/// none and lead to their page.
pub(super) fn talk_about(io: &mut Io, post: &hub::GroupPost) {
    match &post.talk {
        Some(url) => io.go(View::Thread(url.clone())),
        None => _ = crate::links::open_http(&post.url),
    }
}

fn events(hv: &mut HubView, ui: &mut Ui, t: &Theme, io: &mut Io, key: &str) {
    let ((year, month, _), data) = hv.group_events(io, key);
    ui.horizontal(|ui| {
        for (later, icon, name) in [(false, icons::CARET_LEFT, t!("Previous")), (true, icons::CARET_RIGHT, t!("Next"))] {
            if later {
                ui.label(w::text_bold(format!("{} {year}", crate::steam::chat::month_name(month)), 16.0, t.text));
            }
            if w::icon_button(ui, t, icon, name, false, 0).clicked() {
                let (year, month) = month_beside((year, month), later);
                hv.groups.month.insert(key.to_owned(), (year, month, None));
            }
        }
    });
    ui.add_space(8.0);
    let data = match data {
        None => return w::loading(ui, t, t!("Loading…")),
        Some(Err(e)) => {
            if error(ui, t, e) {
                hv.retry(io, Request::GroupEvents { key: key.to_owned(), year, month, language: io.lang() });
            }
            return;
        }
        Some(Ok(data)) => data,
    };
    if data.coming.is_empty() && data.past.is_empty() {
        ui.label(w::text(t!("No events in this month"), 13.0, t.text_faint));
    }
    for e in data.coming.iter().chain(&data.past) {
        ui.horizontal(|ui| {
            ui.label(w::text(format!("{}, {}", ui::date(local_time(e.time)), crate::steam::clock(local_time(e.time))), 13.0, t.text_dim));
            if ui.link(w::text_semibold(&e.title, 14.0, t.text)).on_hover_text(crate::links::where_it_opens()).clicked() {
                crate::links::open_http(&e.url);
            }
        });
        ui.add_space(4.0);
    }
}

fn members(hv: &mut HubView, ui: &mut Ui, t: &Theme, io: &mut Io, key: &str) {
    let search = hv.groups.members.entry(key.to_owned()).or_default();
    ui.horizontal(|ui| {
        let field = ui.add(egui::TextEdit::singleline(&mut search.typed).hint_text(t!("Enter a name or friend code to search...")).desired_width(320.0).margin(vec2(10.0, 7.0))).with_edit_menu();
        let enter = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        if w::button(ui, t, Some(icons::SEARCH), t!("Search"), w::Kind::Primary, w::Size::Md).clicked() || enter {
            (search.sent, search.page) = (search.typed.trim().to_owned(), 1);
        }
    });
    ui.add_space(8.0);
    let (page, words) = (search.page.max(1), search.sent.clone());
    let data = match hv.group_members(io, key) {
        None => return w::loading(ui, t, t!("Loading…")),
        Some(Err(e)) => {
            if error(ui, t, e) {
                hv.retry(io, Request::GroupMembers { key: key.to_owned(), page, search: words, language: io.lang() });
            }
            return;
        }
        Some(Ok(data)) => data,
    };
    ui.label(w::text(&data.shown, 13.0, t.text_dim));
    ui.add_space(6.0);
    let across = (ui.available_width() / 300.0).floor().max(1.0);
    let wide = (ui.available_width() - 8.0 * (across - 1.0)) / across;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
        for m in &data.list {
            let (rect, resp) = ui.allocate_exact_size(vec2(wide - 0.5, 52.0), Sense::click());
            ui.painter().rect_filled(rect, t.corner_small(), if resp.hovered() { t.surface_hover } else { t.surface });
            w::image_or_skeleton(ui, t, Rect::from_min_size(rect.min + vec2(6.0, 6.0), vec2(40.0, 40.0)), &m.avatar, CornerRadius::same(3));
            let color = match m.presence {
                hub::Presence::InGame => t.in_game,
                hub::Presence::Online => t.online,
                hub::Presence::Offline => t.text_dim,
            };
            let p = ui.painter().with_clip_rect(rect.shrink(4.0));
            p.text(rect.min + vec2(56.0, 17.0), egui::Align2::LEFT_CENTER, &m.name, w::font_semibold(13.5), t.text);
            p.text(rect.min + vec2(56.0, 35.0), egui::Align2::LEFT_CENTER, m.lines.join(" · "), w::font(12.0), color);
            let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
            let resp = if let Some((_, rank)) = &m.rank { resp.on_hover_text(rank) } else { resp };
            if resp.clicked() {
                io.go(View::Page("profile".into(), Some(m.id.to_string())));
            }
        }
    });
    ui.add_space(10.0);
    if let Some(to) = pager(ui, t, page, data.pages) {
        hv.groups.members.entry(key.to_owned()).or_default().page = to;
    }
}

fn comments(hv: &mut HubView, ui: &mut Ui, t: &Theme, io: &mut Io, g: &Group) {
    let to = hub::comments_key(g.id);
    let (start, data) = hv.group_comments(ui.ctx(), io, g.id, COMMENTS);
    if g.may_comment && io.state.steam_id != 0 && compose::answer(hv, ui, t, &to, t!("Add a comment|steam"), t!("Post Comment|steam")) {
        let text = hv.drafts.get(&to).map(|d| d.text.trim().to_owned()).unwrap_or_default();
        hv.send_draft(io, &to, Request::GroupComment { group: g.id, text });
    }
    ui.add_space(10.0);
    let data = match data {
        None => return w::loading(ui, t, t!("Loading…")),
        Some(Err(e)) => {
            if error(ui, t, e) {
                hv.retry(io, Request::GroupComments { group: g.id, start, count: COMMENTS });
            }
            return;
        }
        Some(Ok(data)) => data,
    };
    if data.items.is_empty() {
        ui.label(w::text(t!("No comments yet."), 13.0, t.text_faint));
    }
    for c in &data.items {
        w::card(t).show(ui, |ui| {
            ui.set_width(ui.available_width());
            super::author(ui, t, io, c.author, &c.name, 28.0);
            ui.label(w::text(ui::ago(c.time), 12.0, t.text_faint));
            ui.add_space(4.0);
            if let Some(click) = rich::show(ui, t, &rich::parse(&c.html), 13.5) {
                hv.follow(io, click);
            }
        });
        ui.add_space(8.0);
    }
    if let Some(page) = pager(ui, t, start / COMMENTS + 1, data.total.div_ceil(COMMENTS)) {
        hv.pages.insert(to, (page - 1) * COMMENTS);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn started(from: Clan) -> Change {
        Change { account: 1, from, answers: 2, since: Instant::now(), taken: None }
    }

    fn ago(d: Duration) -> Instant {
        Instant::now().checked_sub(d + Duration::from_secs(1)).expect("a computer that runs for a minute")
    }

    #[test]
    fn a_change_ends_when_steams_list_shows_it() {
        let mut c = started(Clan::None);
        assert_eq!(settle(&mut c, Clan::None, None), Wait::On);
        // An answer from before this change does not count.
        assert_eq!(settle(&mut c, Clan::None, Some(&(2, Err("old".into())))), Wait::On);
        // Steam said yes, and its list has not caught up.
        assert_eq!(settle(&mut c, Clan::None, Some(&(3, Ok(())))), Wait::On);
        assert_eq!(settle(&mut c, Clan::Member, Some(&(3, Ok(())))), Wait::Over);
        assert_eq!(settle(&mut started(Clan::Member), Clan::Member, Some(&(3, Err("No".into())))), Wait::Over);
    }

    #[test]
    fn a_change_that_nothing_came_of_says_so() {
        let mut c = Change { taken: Some(ago(LIST)), answers: 3, ..started(Clan::None) };
        assert!(matches!(settle(&mut c, Clan::None, Some(&(3, Ok(())))), Wait::Lost(why) if why.starts_with("Steam took it")));
        let mut c = Change { since: ago(ANSWER), ..started(Clan::None) };
        assert!(matches!(settle(&mut c, Clan::None, None), Wait::Lost(why) if why.starts_with("Steam didn't answer")));
    }

    #[test]
    fn one_change_at_a_time_goes_out_for_a_group() {
        let (id, ctx) = (103582791429521999, egui::Context::default());
        let mut state = State { steam_id: 1, ..Default::default() };
        state.clans.insert(id, Clan::Invited);
        let answer = |state: &State| change_place(state, id, Request::AnswerGroupInvite { group: id, accept: true });
        assert!(matches!(answer(&state), Some(Command::Hub(Request::AnswerGroupInvite { group, accept: true })) if group == id));
        assert!(answer(&state).is_none(), "a double click");
        assert!(changing(&ctx, &state, id).0);
        state.clans.insert(id, Clan::Member);
        assert_eq!(changing(&ctx, &state, id), (false, None));
        assert!(change_place(&state, id, Request::LeaveGroup { group: id }).is_some());
        state.apply(&client::Event::Hub(hub::Response::GroupChanged { group: id, result: Err("No".into()) }));
        assert_eq!(changing(&ctx, &state, id), (false, None), "it can be tried again");
        // What an account has on its way is nothing to the next one.
        assert!(change_place(&state, id, Request::LeaveGroup { group: id }).is_some());
        state.steam_id = 2;
        assert_eq!(changing(&ctx, &state, id), (false, None));
    }

    #[test]
    fn nothing_is_clicked_just_after_the_list_has_changed() {
        let (id, ctx) = (103582791429521998, egui::Context::default());
        let mut state = State { steam_id: 1, ..Default::default() };
        let list = |state: &mut State, place| state.apply(&client::Event::Clans(vec![(id, place)]));
        let join = |state: &State| change_place(state, id, Request::JoinGroup { group: id, key: "owls".into() });
        list(&mut state, Clan::Invited);
        assert!(changing(&ctx, &state, id).0 && join(&state).is_none());
        state.clans_changed = ago(SETTLING).into();
        assert_eq!(changing(&ctx, &state, id), (false, None));
        // The same list once more moves nothing.
        list(&mut state, Clan::Invited);
        assert!(join(&state).is_some());
    }

    #[test]
    fn an_invitation_without_a_name_stands_there_too() {
        let mut state = State::default();
        for (n, name, place) in [(3, "", Clan::Invited), (1, "owls", Clan::Invited), (2, "Bakers", Clan::Invited), (4, "Cats", Clan::Member)] {
            state.clans.insert(n, place);
            state.personas.insert(n, model::Persona { steam_id: n, name: name.into(), ..Default::default() });
        }
        assert_eq!(invitations(&state), [1, 2, 3]);
        assert_eq!([1, 3, 9].map(|n| name_of(&state, n)), ["owls", "Steam group", "Steam group"]);
    }

    #[test]
    fn an_evening_in_seattle_can_be_the_next_month_here() {
        // Noon of these days on the clock of this computer, whatever that is.
        let noon = |y, m, d| {
            let clock = (hub::day_number(y, m, d) * 86_400 + 43_200) as u64;
            hub::EventLine { time: 2 * clock - local_time(clock), ..Default::default() }
        };
        assert_eq!([noon(2026, 12, 31), noon(2027, 1, 1), noon(2025, 12, 31)].map(|e| day_in(&e, (2026, 12))), [Some(31), None, None]);
    }

    #[test]
    fn what_is_far_out_of_view_keeps_its_room_and_is_not_drawn() {
        let ctx = egui::Context::default();
        let frame = |offset: f32| {
            let (mut drawn, mut end) = (Vec::new(), 0.0);
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(400.0, 300.0))), ..Default::default() };
            let mut out = ctx.run_ui(input, |ui| {
                egui::ScrollArea::vertical().vertical_scroll_offset(offset).show(ui, |ui| {
                    for i in 0..50 {
                        in_view(ui, &i.to_string(), |ui| {
                            drawn.push(i);
                            ui.allocate_space(vec2(100.0, 90.0 + i as f32));
                        });
                    }
                    end = ui.cursor().top() + offset;
                });
            });
            out.textures_delta.clear();
            (drawn, end)
        };
        let (all, end) = frame(0.0);
        assert_eq!(all, (0..50).collect::<Vec<_>>(), "each one is measured once");
        let (top, same) = frame(0.0);
        assert!(top.len() < 9 && top[0] == 0, "{top:?}");
        assert_eq!(end, same);
        let (middle, same) = frame(2500.0);
        assert!(middle.len() < 12 && middle[0] > 15, "{middle:?}");
        assert_eq!(end, same);
    }

    #[test]
    fn what_can_be_done_follows_from_where_one_stands() {
        let open = Join::Button("Rejoindre le groupe".into());
        assert_eq!(step(Clan::None, &open), Step::Join("Rejoindre le groupe".into()));
        // Where one stands comes before how the group takes members.
        assert_eq!(step(Clan::Member, &Join::InviteOnly), Step::Leave);
        assert_eq!(step(Clan::Invited, &Join::InviteOnly), Step::Answer);
        assert_eq!(step(Clan::PendingApproval, &open), Step::TakeBack);
        for place in [Clan::RequestDenied, Clan::Kicked, Clan::KickAcknowledged, Clan::Blocked] {
            assert!(matches!(step(place, &open), Step::None(_)), "{place:?}");
        }
        assert!(matches!(step(Clan::None, &Join::InviteOnly), Step::None(_)));
    }

    #[test]
    fn months_go_over_the_end_of_a_year() {
        assert_eq!([month_beside((2026, 12), true), month_beside((2027, 1), false), month_beside((2026, 6), true)], [(2027, 1), (2026, 12), (2026, 7)]);
    }

    #[test]
    fn a_group_goes_by_its_name_unless_that_reads_as_an_id() {
        let named = |url: &str| key_of(&Group { id: 103582791429521412, url: url.into(), ..Default::default() });
        assert_eq!([named("NightOwls"), named("1337")], ["nightowls", "1337"]);
        assert_eq!([named(""), named("103582791429521999")], ["103582791429521412"; 2]);
    }
}
