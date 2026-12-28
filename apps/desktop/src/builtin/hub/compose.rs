//! Writing in the community: a new discussion, an answer, a comment. A text
//! stays in its field until Steam has taken it, and it goes out once however
//! often the button is pressed. The Steam interface draws its own forms with
//! what is here (`steam/hub_write.rs`).

use super::{HubView, Io, View, rich};
use client::Command;
use client::community_actions::{NewTopicForm, ReplyTarget, UNSURE, new_topic_form};
use client::hub::{self, Post, Request};
use egui::text::{CCursor, CCursorRange};
use egui::{Align, Layout, Margin, Stroke, Ui, vec2};
use i18n::t;
use std::time::{Duration, Instant};
use ui::widgets::EditMenu;
use ui::{Theme, icons, widgets as w};

/// The form itself waits 20 seconds for its answer. The sign-in to Steam's
/// website can come before it.
const PATIENCE: Duration = Duration::from_secs(90);

/// Something that is being written.
#[derive(Debug, Default)]
pub(super) struct Draft {
    /// Of a discussion.
    pub title: String,
    pub text: String,
    /// Steam's value for the forum that was chosen.
    pub forum: Option<String>,
    pub preview: bool,
    /// The form for a new discussion is open. What is in it stays when it closes.
    pub open: bool,
    /// Why it is not posted.
    pub error: Option<String>,
    /// How many answers there were when it was sent, and when that was.
    sent: Option<(u32, Instant)>,
    /// The page of the discussion the answer will stand on.
    page: u32,
    /// The field is to be looked at: a quote was put into it.
    show: bool,
    /// The forum of a new discussion, by Steam's numbers for it.
    place: String,
}

impl Draft {
    pub fn sending(&self) -> bool {
        self.sent.is_some()
    }

    /// Whether the field is to come into view. True once.
    pub fn take_show(&mut self) -> bool {
        std::mem::take(&mut self.show)
    }
}

fn answers(io: &Io, to: &str) -> u32 {
    io.state.hub.posted.get(to).map_or(0, |(n, _)| *n)
}

/// Ask again for the pages that what was written for `to` can stand on.
fn read_again(io: &mut Io, to: &str) {
    let (pages, language) = (&io.state.hub, io.lang());
    let page = |key: &str| key.rsplit_once('#').filter(|(of, _)| *of == to)?.1.parse::<u32>().ok();
    let threads = pages.threads.iter().filter_map(|(key, _)| Some(Request::Thread { url: to.into(), page: page(key)?, language: language.clone() }));
    let topics = pages.topics.iter().filter_map(|(key, _)| {
        let (app, forum) = to.split_once('/')?;
        Some(Request::Topics { app_id: app.parse().ok()?, forum: forum.into(), page: page(key)?, language: language.clone() })
    });
    let comments = pages.group_comments.iter().filter(|((group, ..), _)| hub::comments_key(*group) == to).map(|((group, start, count), _)| Request::GroupComments { group: *group, start: *start, count: *count });
    io.cmds.extend(threads.chain(topics).chain(comments).map(Command::Hub));
}

impl HubView {
    /// Send what was written for `to`, unless it is on its way.
    pub(super) fn send_draft(&mut self, io: &mut Io, to: &str, request: Request) {
        let draft = self.drafts.entry(to.to_owned()).or_default();
        if draft.sending() {
            return;
        }
        draft.sent = Some((answers(io, to), Instant::now()));
        draft.error = None;
        io.send(Command::Hub(request));
    }

    /// What was posted and its address, once Steam has taken it. If it was
    /// refused the draft stays and says why.
    pub(super) fn posted(&mut self, ctx: &egui::Context, io: &mut Io, to: &str) -> Option<(Draft, String)> {
        let draft = self.drafts.get_mut(to)?;
        let (before, since) = draft.sent?;
        let error = match io.state.hub.posted.get(to).filter(|(n, _)| *n > before) {
            Some((_, Ok(address))) => return Some((self.drafts.remove(to)?, address.clone())),
            Some((_, Err(e))) => e.clone(),
            None if since.elapsed() >= PATIENCE => {
                read_again(io, to);
                UNSURE.into()
            }
            None => {
                ctx.request_repaint_after(Duration::from_secs(1));
                return None;
            }
        };
        (draft.sent, draft.error) = (None, Some(error));
        // The field and the button were off meanwhile, and the keyboard went with them.
        ctx.memory_mut(|m| {
            if m.focused().is_none() {
                m.request_focus(field_id(to));
            }
        });
        None
    }

    /// One forum has several addresses: `discussions/` is also that of one with
    /// a number, and a group has an id and a name. What was written at another
    /// address of this forum comes along to `to`.
    pub(super) fn gather(&mut self, to: &str, form: &NewTopicForm) {
        let place = format!("{}/{}/{}", form.owner, form.forum_type, form.feature);
        let here = self.drafts.get(to);
        let free = here.is_none_or(|d| !d.sending() && d.title.is_empty() && d.text.is_empty());
        let open = here.is_some_and(|d| d.open);
        let other = self.drafts.iter().find(|(key, d)| *key != to && d.place == place && !d.sending()).map(|(key, _)| key.clone());
        if let Some(draft) = other.filter(|_| free).and_then(|key| self.drafts.remove(&key)) {
            self.drafts.insert(to.to_owned(), Draft { open: draft.open || open, ..draft });
        }
        if let Some(draft) = self.drafts.get_mut(to) {
            draft.place = place;
        }
    }

    /// Answer the discussion at `url` with its draft. `page` is where the
    /// answer will stand.
    pub(super) fn send_reply(&mut self, io: &mut Io, url: &str, target: &ReplyTarget, page: u32) {
        let draft = self.drafts.entry(url.to_owned()).or_default();
        if !draft.sending() {
            draft.page = page;
        }
        let request = Request::Reply { thread_url: url.to_owned(), target: target.clone(), text: draft.text.trim().to_owned() };
        self.send_draft(io, url, request);
    }

    /// After an answer: show the page it stands on.
    pub(super) fn reply_posted(&mut self, ctx: &egui::Context, io: &mut Io, url: &str) {
        if let Some((draft, _)) = self.posted(ctx, io, url) {
            self.pages.insert(url.to_owned(), draft.page);
        }
    }

    /// Start a discussion with the draft for the forum `to`.
    pub(super) fn send_topic(&mut self, io: &mut Io, to: &str, form: &NewTopicForm) {
        let draft = self.drafts.entry(to.to_owned()).or_default();
        // What can't be posted is not sent.
        if let Err(e) = new_topic_form(form, "", &draft.title, &draft.text, draft.forum.as_deref()) {
            draft.error = Some(e);
            return;
        }
        let request = Request::NewTopic { key: to.to_owned(), form: form.clone(), subject: draft.title.trim().to_owned(), text: draft.text.trim().to_owned(), subforum: draft.forum.clone() };
        self.send_draft(io, to, request);
    }

    /// After a discussion was started: go there.
    pub(super) fn topic_posted(&mut self, ctx: &egui::Context, io: &mut Io, to: &str) {
        if let Some((_, address)) = self.posted(ctx, io, to)
            && let Some(thread @ View::Thread(_)) = super::route(&address)
        {
            io.go(thread);
        }
    }

    /// Put a post into the answer to the discussion at `url`.
    pub(super) fn quote(&mut self, ctx: &egui::Context, url: &str, post: &Post, opening: bool) {
        let draft = self.drafts.entry(url.to_owned()).or_default();
        if draft.sending() {
            return;
        }
        if !draft.text.is_empty() {
            draft.text.push_str("\n\n");
        }
        draft.text.push_str(&quoted(post, opening));
        draft.show = true;
        let id = field_id(url);
        let mut state = egui::TextEdit::load_state(ctx, id).unwrap_or_default();
        state.cursor.set_char_range(Some(CCursorRange::one(CCursor::new(draft.text.chars().count()))));
        state.store(ctx, id);
        ctx.memory_mut(|m| m.request_focus(id));
    }
}

/// The field for the text of a draft.
pub(super) fn field_id(to: &str) -> egui::Id {
    egui::Id::unique(("hub-draft", to))
}

/// A post as Steam's page puts it into an answer.
fn quoted(post: &Post, opening: bool) -> String {
    let name: String = post.name.chars().filter(|c| !matches!(c, '[' | ']' | ';')).collect();
    let id = if opening { String::new() } else { format!(";{}", post.id) };
    format!("[quote={name}{id}]{} [/quote]\n", without_deep_quotes(post.raw.trim()))
}

/// `text` without the quotes that stand inside quotes.
fn without_deep_quotes(text: &str) -> String {
    let small = text.to_ascii_lowercase();
    let (mut out, mut from, mut search, mut depth) = (String::new(), 0, 0, 0);
    while let Some((at, tag, step)) = [("[quote", 1), ("[/quote]", -1)].into_iter().filter_map(|(tag, step)| Some((search + small[search..].find(tag)?, tag, step))).min() {
        let end = if step > 0 { at } else { at + tag.len() };
        if depth < 2 {
            out.push_str(&text[from..end]);
        }
        (from, search, depth) = (end, at + tag.len(), depth + step);
    }
    out + &text[from..]
}

/// What a button puts around the selected words.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Format {
    Bold,
    Italic,
    Underline,
    Strike,
    Heading,
    Spoiler,
    Quote,
    Code,
    Link,
    List,
}

impl Format {
    const ALL: [Format; 10] = [Format::Bold, Format::Italic, Format::Underline, Format::Strike, Format::Heading, Format::Spoiler, Format::Quote, Format::Code, Format::Link, Format::List];

    fn tags(self) -> (&'static str, &'static str) {
        match self {
            Format::Bold => ("[b]", "[/b]"),
            Format::Italic => ("[i]", "[/i]"),
            Format::Underline => ("[u]", "[/u]"),
            Format::Strike => ("[strike]", "[/strike]"),
            Format::Heading => ("[h1]", "[/h1]"),
            Format::Spoiler => ("[spoiler]", "[/spoiler]"),
            Format::Quote => ("[quote]", "[/quote]"),
            Format::Code => ("[code]", "[/code]"),
            Format::Link => ("[url=https://]", "[/url]"),
            Format::List => ("[list]\n[*]", "\n[/list]"),
        }
    }

    /// What stands on the button, and what it does.
    fn face(self) -> (&'static str, &'static str) {
        match self {
            Format::Bold => ("B", t!("Bold")),
            Format::Italic => ("I", t!("Italic")),
            Format::Underline => ("U", t!("Underline")),
            Format::Strike => ("S", t!("Strikethrough")),
            Format::Heading => ("H1", t!("Heading")),
            Format::Spoiler => (icons::EYE_SLASH, t!("Spoiler")),
            Format::Quote => ("“ ”", t!("Quote")),
            Format::Code => ("</>", t!("Code")),
            Format::Link => (icons::LINK, t!("Link")),
            Format::List => (icons::LIST, t!("List")),
        }
    }
}

/// Put the tags of `format` around the letters `from..to`. Returns where the
/// same letters stand afterwards.
fn apply(text: &mut String, from: usize, to: usize, format: Format) -> (usize, usize) {
    let count = text.chars().count();
    let (from, to) = (from.min(to).min(count), from.max(to).min(count));
    let byte = |c: usize| text.char_indices().nth(c).map_or(text.len(), |(i, _)| i);
    let (open, close) = format.tags();
    let (a, b) = (byte(from), byte(to));
    text.insert_str(b, close);
    text.insert_str(a, open);
    let shift = open.chars().count();
    (from + shift, to + shift)
}

/// The buttons for the text in the field `id`.
fn formats(ui: &mut Ui, t: &Theme, id: egui::Id, text: &mut String) {
    for format in Format::ALL {
        let (face, name) = format.face();
        let button = w::button(ui, t, None, face, w::Kind::Secondary, w::Size::Sm).on_hover_text(name);
        button.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), name));
        if button.clicked() {
            let end = text.chars().count();
            let mut state = egui::TextEdit::load_state(ui.ctx(), id).unwrap_or_default();
            let (a, b) = state.cursor.char_range().map_or((end, end), |r| (r.primary.index.into(), r.secondary.index.into()));
            let (from, to) = apply(text, a, b, format);
            state.cursor.set_char_range(Some(CCursorRange::two(CCursor::new(from), CCursor::new(to))));
            state.store(ui.ctx(), id);
            ui.memory_mut(|m| m.request_focus(id));
        }
    }
}

/// A field in the form of the theme.
fn field(ui: &mut Ui, t: &Theme, add: impl FnOnce(&mut Ui) -> egui::Response) -> egui::Response {
    egui::Frame::new().fill(t.raised).stroke(Stroke::new(1.0, t.border)).corner_radius(t.corner_small()).inner_margin(Margin::symmetric(12, 10)).show(ui, add).inner
}

fn text_field(ui: &mut Ui, t: &Theme, draft: &mut Draft, id: egui::Id, hint: &str, rows: usize) {
    let enabled = !draft.sending();
    let resp = field(ui, t, |ui| {
        let edit = egui::TextEdit::multiline(&mut draft.text).id(id).hint_text(w::text(hint, 13.5, t.text_dim)).font(w::font(13.5)).text_color(t.text);
        ui.add_enabled(enabled, edit.frame(egui::Frame::NONE).desired_rows(rows).desired_width(f32::INFINITY)).with_edit_menu()
    });
    if draft.take_show() {
        resp.scroll_to_me(Some(Align::Center));
    }
}

/// Everybody reads it, why it is not posted, and the button. True when it was pressed.
fn foot(ui: &mut Ui, t: &Theme, draft: &Draft, label: &str, ready: bool) -> bool {
    if let Some(e) = &draft.error {
        ui.add(egui::Label::new(w::text(i18n::tr_dyn(e), 13.0, t.danger)).wrap());
    }
    ui.horizontal(|ui| {
        ui.label(w::text(t!("Everyone can see what you post here."), 12.0, t.text_faint));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let label = if draft.sending() { t!("Posting…") } else { label };
            ui.add_enabled_ui(ready && !draft.sending(), |ui| w::button(ui, t, Some(icons::SEND), label, w::Kind::Primary, w::Size::Md).clicked()).inner
        })
        .inner
    })
    .inner
}

/// The field for a text of its own: an answer or a comment. True when it is to be sent.
pub(super) fn answer(hv: &mut HubView, ui: &mut Ui, t: &Theme, to: &str, hint: &str, label: &str) -> bool {
    let id = field_id(to);
    let draft = hv.drafts.entry(to.to_owned()).or_default();
    text_field(ui, t, draft, id, hint, 3);
    ui.add_space(6.0);
    ui.add_enabled_ui(!draft.sending(), |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
            formats(ui, t, id, &mut draft.text);
        });
    });
    ui.add_space(6.0);
    foot(ui, t, draft, label, !draft.text.trim().is_empty())
}

/// The form for a new discussion, over the topics of a forum.
pub(super) fn topic(hv: &mut HubView, ui: &mut Ui, t: &Theme, io: &mut Io, to: &str, form: &NewTopicForm) {
    let Some(mut draft) = hv.drafts.remove(to) else { return };
    let mut submit = false;
    let id = field_id(to);
    w::card(t).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 8.0;
        ui.horizontal(|ui| {
            ui.label(w::text_bold(t!("Start a New Discussion"), 16.0, t.text));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                draft.open &= !w::icon_button(ui, t, icons::X, t!("Close"), false, 0).clicked();
            });
        });
        let enabled = !draft.sending();
        field(ui, t, |ui| {
            let edit = egui::TextEdit::singleline(&mut draft.title).hint_text(w::text(t!("Title"), 14.0, t.text_dim)).font(w::font(14.0)).text_color(t.text);
            ui.add_enabled(enabled, edit.frame(egui::Frame::NONE).desired_width(f32::INFINITY)).with_edit_menu()
        });
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
            w::segmented(ui, t, &mut draft.preview, &[(false, t!("Write")), (true, t!("Preview"))]);
            if !draft.preview {
                ui.add_enabled_ui(!draft.sending(), |ui| formats(ui, t, id, &mut draft.text));
            }
        });
        if draft.preview {
            ui.set_min_height(120.0);
            if draft.text.trim().is_empty() {
                ui.label(w::text(t!("Nothing to preview yet."), 13.0, t.text_dim));
            } else if let Some(click) = rich::show(ui, t, &rich::parse(draft.text.trim()), 14.0) {
                hv.follow(io, click);
            }
        } else {
            text_field(ui, t, &mut draft, id, t!("Say something…"), 8);
        }
        if form.subforums.len() > 1 {
            ui.horizontal(|ui| {
                ui.label(w::text(t!("Post in:|forum"), 13.0, t.text_dim));
                let now = draft.forum.as_deref().and_then(|v| form.subforums.iter().find(|s| s.value == v)).or_else(|| form.default_subforum());
                egui::ComboBox::from_id_salt(id.with("forum")).selected_text(now.map_or("", |s| &s.name)).show_ui(ui, |ui| {
                    for forum in &form.subforums {
                        if ui.selectable_label(now == Some(forum), &forum.name).clicked() {
                            draft.forum = Some(forum.value.clone());
                        }
                    }
                });
            });
        }
        submit = foot(ui, t, &draft, t!("Post discussion"), !draft.title.trim().is_empty() && !draft.text.trim().is_empty());
    });
    ui.add_space(14.0);
    hv.drafts.insert(to.to_owned(), draft);
    if submit {
        hv.send_topic(io, to, form);
    }
}

/// Why the account can't start a discussion in this forum, if it can't.
pub(super) fn topic_barred(io: &Io, form: &NewTopicForm) -> Option<&'static str> {
    if io.state.steam_id == 0 || !form.has_form {
        Some(t!("Sign in to start a discussion."))
    } else if form.banned {
        Some(t!("You are banned from this place."))
    } else if !form.can_post {
        Some(t!("You can't write in this place."))
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use client::hub::Response;
    use client::{Event, State};

    const THREAD: &str = "https://steamcommunity.com/app/620/discussions/0/3001/";

    #[test]
    fn puts_tags_around_the_selected_words() {
        let mut s = "say hello now".to_string();
        let (a, b) = apply(&mut s, 4, 9, Format::Bold);
        assert_eq!((s.as_str(), &s[a..b]), ("say [b]hello[/b] now", "hello"));
        // Selected backwards, past the end, and in other alphabets.
        let mut s = "привет мир".to_string();
        let (a, b) = apply(&mut s, 40, 7, Format::Spoiler);
        assert_eq!((s.as_str(), s.chars().skip(a).take(b - a).collect::<String>().as_str()), ("привет [spoiler]мир[/spoiler]", "мир"));
        let mut s = "one".to_string();
        apply(&mut s, 0, 3, Format::List);
        assert_eq!(s, "[list]\n[*]one\n[/list]");
    }

    #[test]
    fn a_quote_names_its_post_and_keeps_one_quote_inside() {
        let post = |raw: &str| Post { id: 77, name: "Fer[r]is;".into(), raw: raw.into(), ..Default::default() };
        assert_eq!(quoted(&post(" Same here. \n"), false), "[quote=Ferris;77]Same here. [/quote]\n");
        assert_eq!(quoted(&post("How?"), true), "[quote=Ferris]How? [/quote]\n");
        assert_eq!(without_deep_quotes("a [quote=x]b[/quote] c"), "a [quote=x]b[/quote] c");
        assert_eq!(without_deep_quotes("[QUOTE]B[quote=é]Ç[/quote]D[/quote]E"), "[QUOTE]BD[/quote]E");
        // Tags that nobody closed or opened.
        assert_eq!(without_deep_quotes("[/quote]a[quote]b"), "[/quote]a[quote]b");
    }

    /// What `add` sends in one go.
    fn sent(hv: &mut HubView, state: &State, add: impl FnOnce(&mut HubView, &mut Io)) -> Vec<Request> {
        let local = local::LocalState::default();
        let mut io = Io::new(state, &local, false);
        add(hv, &mut io);
        io.cmds.into_iter().filter_map(|c| if let Command::Hub(r) = c { Some(r) } else { None }).collect()
    }

    #[test]
    fn an_answer_goes_out_once_and_stays_until_steam_has_taken_it() {
        let (mut hv, mut state, ctx) = (HubView::default(), State { steam_id: 1, ..Default::default() }, egui::Context::default());
        let target = ReplyTarget { owner: "1".into(), feature: "2".into(), topic: "3".into(), ..Default::default() };
        hv.drafts.entry(THREAD.into()).or_default().text = " Same here. ".into();
        let press = |hv: &mut HubView, state: &State| sent(hv, state, |hv, io| hv.send_reply(io, THREAD, &target, 4)).len();
        assert_eq!((press(&mut hv, &state), press(&mut hv, &state), press(&mut hv, &state)), (1, 0, 0), "a double click");
        let look = |hv: &mut HubView, state: &State| sent(hv, state, |hv, io| hv.reply_posted(&ctx, io, THREAD));
        look(&mut hv, &state);
        assert!(hv.drafts[THREAD].sending());
        // A refusal: the text is still there, with Steam's words, and it can be sent again.
        let answer = |state: &mut State, result| state.apply(&Event::Hub(Response::Posted { to: THREAD.into(), result }));
        answer(&mut state, Err("You are posting too often.".into()));
        look(&mut hv, &state);
        let draft = &hv.drafts[THREAD];
        assert_eq!((draft.text.as_str(), draft.error.as_deref(), draft.sending()), (" Same here. ", Some("You are posting too often."), false));
        assert_eq!(press(&mut hv, &state), 1);
        assert!(hv.drafts[THREAD].error.is_none());
        // The old refusal is no answer to the second try.
        look(&mut hv, &state);
        assert!(hv.drafts[THREAD].sending());
        answer(&mut state, Ok(String::new()));
        look(&mut hv, &state);
        assert!(hv.drafts.is_empty());
        assert_eq!(hv.pages[THREAD], 4);
    }

    #[test]
    fn an_answer_that_never_comes_gives_the_text_back_and_reads_the_pages_again() {
        let (forum, comments, group) = ("0/groups/owls/discussions/", "group:103582791429521412", 103582791429521412);
        for (to, again) in [(THREAD, vec!["Thread 2", "Thread 7"]), (forum, vec!["Topics groups/owls/discussions/ 1"]), (comments, vec!["Comments 50"])] {
            let (mut hv, mut state, ctx) = (HubView::default(), State::default(), egui::Context::default());
            for key in [format!("{THREAD}#2"), format!("{THREAD}#7"), "https://steamcommunity.com/app/620/discussions/0/9/#1".into()] {
                state.apply(&Event::Hub(Response::Thread { key, result: Ok(Default::default()) }));
            }
            for key in [format!("{forum}#1"), "620/#1".into()] {
                state.apply(&Event::Hub(Response::Topics { key, result: Ok(Default::default()) }));
            }
            state.apply(&Event::Hub(Response::GroupComments { group, start: 50, count: 50, result: Ok(Default::default()) }));
            let draft = hv.drafts.entry(to.into()).or_default();
            (draft.text, draft.sent) = ("Hello".into(), Instant::now().checked_sub(PATIENCE).map(|at| (0, at)));
            let mut asked: Vec<String> = sent(&mut hv, &state, |hv, io| assert!(hv.posted(&ctx, io, to).is_none()))
                .into_iter()
                .map(|r| match r {
                    Request::Thread { url, page, .. } if url == THREAD => format!("Thread {page}"),
                    Request::Topics { app_id: 0, forum, page, .. } => format!("Topics {forum} {page}"),
                    Request::GroupComments { start, .. } => format!("Comments {start}"),
                    other => format!("{other:?}"),
                })
                .collect();
            asked.sort();
            assert_eq!(asked, again);
            let draft = &hv.drafts[to];
            assert!(!draft.sending() && draft.error.as_deref() == Some(UNSURE) && draft.text == "Hello");
            assert_eq!(ctx.memory(|m| m.focused()), Some(field_id(to)), "the keyboard is back in the field");
            assert!(sent(&mut hv, &state, |hv, io| assert!(hv.posted(&ctx, io, to).is_none())).is_empty(), "once");
        }
    }

    #[test]
    fn a_text_follows_to_another_address_of_its_forum() {
        let mut hv = HubView::default();
        let form = |feature: &str| NewTopicForm { owner: "2000".into(), forum_type: "General".into(), feature: feature.into(), ..Default::default() };
        let (short, long, other) = ("0/groups/owls/discussions/", "0/groups/owls/discussions/3/", "0/groups/owls/discussions/0/");
        hv.gather(short, &form("3"));
        assert!(hv.drafts.is_empty());
        *hv.drafts.entry(short.into()).or_default() = Draft { title: "Chess".into(), text: "Who?".into(), ..Default::default() };
        hv.gather(short, &form("3"));
        // Another forum of the group is another one.
        hv.drafts.entry(other.into()).or_default().open = true;
        hv.gather(other, &form("0"));
        assert_eq!(hv.drafts[other].title, "");
        hv.drafts.entry(long.into()).or_default().open = true;
        hv.gather(long, &form("3"));
        assert_eq!((hv.drafts[long].title.as_str(), hv.drafts[long].text.as_str(), hv.drafts[long].open), ("Chess", "Who?", true));
        assert!(!hv.drafts.contains_key(short));
        // One that is on its way waits for its answer where it was sent.
        hv.drafts.get_mut(long).unwrap().sent = Some((0, Instant::now()));
        hv.gather(short, &form("3"));
        assert!(hv.drafts.contains_key(long) && !hv.drafts.contains_key(short));
    }

    #[test]
    fn a_new_discussion_opens_and_a_bad_one_is_not_sent() {
        let (mut hv, mut state, ctx) = (HubView::default(), State { steam_id: 1, ..Default::default() }, egui::Context::default());
        let form = NewTopicForm { owner: "1".into(), forum_type: "General".into(), can_post: true, has_form: true, ..Default::default() };
        hv.drafts.entry("620/".into()).or_default().title = "Title".into();
        assert!(sent(&mut hv, &state, |hv, io| hv.send_topic(io, "620/", &form)).is_empty());
        assert_eq!(hv.drafts["620/"].error.as_deref(), Some("Write something first."));
        hv.drafts.get_mut("620/").unwrap().text = "Text".into();
        for times in [1, 0] {
            assert_eq!(sent(&mut hv, &state, |hv, io| hv.send_topic(io, "620/", &form)).len(), times);
        }
        state.apply(&Event::Hub(Response::Posted { to: "620/".into(), result: Ok(THREAD.into()) }));
        let local = local::LocalState::default();
        let mut io = Io::new(&state, &local, false);
        hv.topic_posted(&ctx, &mut io, "620/");
        assert_eq!(io.open, [View::Thread(THREAD.into())]);
        assert!(hv.drafts.is_empty());
    }

    #[test]
    fn quotes_gather_in_the_answer() {
        let (mut hv, ctx) = (HubView::default(), egui::Context::default());
        let post = Post { id: 7, name: "Nova".into(), raw: "Yes".into(), ..Default::default() };
        hv.quote(&ctx, THREAD, &post, true);
        hv.quote(&ctx, THREAD, &post, false);
        assert_eq!(hv.drafts[THREAD].text, "[quote=Nova]Yes [/quote]\n\n\n[quote=Nova;7]Yes [/quote]\n");
    }
}
