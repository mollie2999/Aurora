//! An invitation to a game in a chat: Steam's card, and the sentence that is
//! there instead once the invitation is over.
//!
//! Steam's card also has the friends who play along, and "Play & Voice Chat" when
//! the friend is in a voice chat. Aurora doesn't know the former, and the latter
//! waits for calls. Whether Remote Play is allowed in this country is a question
//! that Steam puts to its engine: Valve's program answers it when it opens.

use super::chat::{SQUARE, box_light, fine, now, time_of_day};
use super::friends::{game_icon, hand, over, spot};
use super::{friends_menu as menu, glyphs};
use crate::builtin::community::accept_invite;
use client::State as Client;
use egui::text::{LayoutJob, TextFormat};
use egui::{Align, Align2, Color32, CornerRadius, Id, Rect, Role, Sense, Shadow, Ui, Vec2, WidgetInfo, pos2, vec2};
use extensions::Action;
use i18n::t;
use model::{AppId, GameInvite, SteamId, art};
use ui::Theme;
use ui::steam_style::{self as s, hex};
use ui::widgets as w;

/// After six hours an invitation is over.
const LASTS: u64 = 21_600;
const WORDS: Color32 = hex(0xb5bec8);

/// An invitation in a chat.
pub(super) struct Invited<'a> {
    pub invite: &'a GameInvite,
    pub from: SteamId,
    /// Who is in the chat besides me.
    pub to: String,
    pub time: u64,
    /// It came as a link, which Aurora sends. A friend can send that without
    /// being in the game.
    pub link: bool,
}

/// What became of the invitations of a friend, by their times. A newer one ends
/// those before it, and so does an answer.
/// shortcut: forgotten when Aurora closes, where Steam keeps it on the disk; save
/// it with the friends list if somebody misses that.
#[derive(Clone, Copy, Default, PartialEq)]
struct Seen {
    newest: u64,
    answered: u64,
    accepted: u64,
}

/// What an invitation looks like now.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Look {
    Mine,
    Card,
    Accepted,
    Over,
}

impl Seen {
    /// `plays`: the friend is in the game now.
    fn look(&self, time: u64, now: u64, plays: bool) -> Look {
        if now.saturating_sub(time) > LASTS || time < self.newest || !plays || (time <= self.answered && time != self.accepted) {
            Look::Over
        } else if time == self.accepted {
            Look::Accepted
        } else {
            Look::Card
        }
    }
}

/// Where the reason is why Valve's programs did not take this invitation.
fn refusal(path: &str) -> Id {
    Id::unique(("steam-game-invite-refused", path))
}

/// Valve's programs did not take the invitation behind `path`, see
/// [`GameInvite::remote_play_path`]: its card comes back, with the reason on it.
pub fn refused(ctx: &egui::Context, path: &str, why: String) {
    ctx.data_mut(|d| d.insert_temp(refusal(path), why));
}

/// The games of invitations in `event` that have no name here.
pub fn nameless(state: &Client, event: &client::Event) -> Vec<AppId> {
    use client::Event::*;
    let invites: Vec<_> = match event {
        Message(m) => vec![&m.invite],
        History { messages, .. } => messages.iter().map(|m| &m.invite).collect(),
        GroupMessage(m) => vec![&m.invite],
        GroupHistory { messages, .. } => messages.iter().map(|m| &m.invite).collect(),
        _ => return Vec::new(),
    };
    invites.into_iter().flatten().map(|invite| invite.app_id).filter(|app| state.app_name(*app).is_none()).collect()
}

/// Draws the invitation and gives what a click asks for.
pub(super) fn show(ui: &mut Ui, t: &Theme, state: &Client, m: &Invited, asked: &mut Option<Action>) {
    let app = m.invite.app_id;
    let name = game(state, app);
    let id = Id::unique(("steam-game-invites", m.from));
    let was = ui.data(|d| d.get_temp::<Seen>(id)).unwrap_or_default();
    let mut seen = Seen { newest: was.newest.max(m.time), ..was };
    let friend = state.persona(m.from);
    let plays = m.link || friend.in_game() && friend.game_app_id == Some(app);
    let look = if m.from == state.steam_id { Look::Mine } else { seen.look(m.time, now(), plays) };
    let refusal = m.invite.remote_play_path(m.from).map(|path| refusal(&path));
    let why = refusal.and_then(|id| ui.data(|d| d.get_temp::<String>(id))).filter(|_| look == Look::Accepted);
    if look == Look::Card || why.is_some() {
        let answer = card(ui, t, m, &friend.display_name(), &name, why.as_deref());
        if let Some(taken) = answer {
            (seen.answered, seen.accepted) = (m.time, if taken { m.time } else { 0 });
            refusal.inspect(|id| ui.data_mut(|d| d.remove::<String>(*id)));
        }
        if answer == Some(true) {
            *asked = Some(accept_invite(m.invite, m.from));
        }
    } else {
        // Steam may have lost it all the same, so an accepted one can go out again.
        let again = m.invite.remoteplay.as_ref().filter(|_| look == Look::Accepted).map(|_| accept_invite(m.invite, m.from));
        sentence(ui, state, app, &name, &told(m.invite, look, &m.to, &friend.display_name(), SLOT), look == Look::Accepted, again, asked);
    }
    if seen != was {
        ui.data_mut(|d| d.insert_temp(id, seen));
        // One that this one ends is drawn already.
        ui.ctx().request_repaint();
    }
}

/// Steam has no name for a game that isn't out, and says so.
fn game(state: &Client, app: AppId) -> String {
    state.app_name(app).unwrap_or(t!("Unreleased Game|steam")).to_owned()
}

/// What a notification or a list says about an invitation from `from`. `to` is
/// the friend or the group that the chat is with.
pub fn notice(state: &Client, invite: &GameInvite, from: SteamId, to: &str) -> String {
    let look = if from == state.steam_id { Look::Mine } else { Look::Over };
    told(invite, look, to, &state.persona(from).display_name(), &game(state, invite.app_id))
}

/// The sentence for an invitation that is no card, with `game` for the name of the game.
fn told(invite: &GameInvite, look: Look, to: &str, from: &str, game: &str) -> String {
    let [to, from] = [to, from].map(|name| name.replace(SLOT, ""));
    match (look, invite.remoteplay.is_some()) {
        (Look::Mine, false) => t!("You asked {name} to play {game}", name = to, game = game),
        (Look::Mine, true) => t!("Steam Remote Play: you asked {name} to play {game}", name = to, game = game),
        (Look::Accepted, false) => t!("You said yes to {game}", game = game),
        (Look::Accepted, true) => t!("You said yes to {game} over Steam Remote Play", game = game),
        (_, false) => t!("{name} wants to play {game} with you", name = from, game = game),
        (_, true) => t!("Steam Remote Play: {name} wants to play {game} with you", name = from, game = game),
    }
}

/// Stands for the game in a sentence: its icon goes over this wide space, and its
/// name after it.
const SLOT: &str = "\u{2003}";

/// A sentence with the icon of the game in it. A click opens the menu of the game.
#[allow(clippy::too_many_arguments)]
fn sentence(ui: &mut Ui, state: &Client, app: AppId, name: &str, told: &str, bright: bool, again: Option<Action>, asked: &mut Option<Action>) {
    let plain = TextFormat { italics: true, line_height: Some(18.0), ..TextFormat::simple(w::font(14.0), Color32::PLACEHOLDER) };
    // 16 for the icon and 4 on both sides of it.
    let wide = ui.fonts_mut(|f| w::font(24.0 * 24.0 / f.glyph_width(&w::font(24.0), '\u{2003}').max(1.0)));
    let mut job = LayoutJob::default();
    job.wrap.max_width = ui.available_width().max(1.0);
    let (before, after) = told.split_once(SLOT).unwrap_or((told, ""));
    job.append(before, 0.0, plain.clone());
    job.append(SLOT, 0.0, TextFormat { font_id: wide, ..plain.clone() });
    job.append(&format!("{name}{after}"), 0.0, plain);
    let words = ui.painter().layout_job(job);
    let (rect, resp) = ui.allocate_exact_size(words.size(), Sense::click());
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, told.replace(SLOT, name)));
    // Steam makes it a fifth brighter under the pointer, and leaves an accepted one so.
    let color = w::mix(hex(0xc1c6cf), hex(0xe8eef8), if bright { 1.0 } else { over(ui, &resp) });
    let slot = words.rows.iter().find_map(|row| row.glyphs.iter().find(|g| g.chr == '\u{2003}').map(|g| pos2(row.pos.x + g.pos.x, row.rect().center().y)));
    if let Some(at) = slot {
        game_icon(ui, state, app, Rect::from_center_size(rect.min + at.to_vec2() + vec2(12.0, 0.0), Vec2::splat(16.0)), 0);
    }
    ui.painter().galley(rect.min, words, color);
    s::focus(ui, &resp, rect, 2);
    menu::under(&hand(resp), egui::RectAlign::BOTTOM_START, |rows| menu::game(rows, state, app, name, again, asked));
}

/// Steam's card: the picture of the game at the left, and at the right who
/// invites to what. `why`: what kept it from Valve's programs the last time.
/// `Some`: whether the invitation was taken or closed.
fn card(ui: &mut Ui, t: &Theme, m: &Invited, from: &str, name: &str, why: Option<&str>) -> Option<bool> {
    let wide = ui.available_width().min(656.0);
    // Both halves have 16 points inside, and the right one gets two thirds.
    let third = ((wide - 64.0) / 3.0).max(1.0);
    let picture = vec2(third, third * 215.0 / 460.0);
    let layout = |text: &str, font, color, line: f32, apart: f32| {
        let format = TextFormat { line_height: Some(line), extra_letter_spacing: apart, ..TextFormat::simple(font, color) };
        let mut job = LayoutJob::single_section(text.to_owned(), format);
        job.wrap.max_width = 2.0 * third;
        ui.painter().layout_job(job)
    };
    let invites = if m.invite.remoteplay.is_some() { t!("{name} wants to play over Remote Play Together", name = from) } else { t!("{name} invited you to play", name = from) };
    let label = layout(&invites, w::font(14.0), WORDS, 17.0, 0.0);
    let title = layout(name, s::font_light(28.0), Color32::WHITE, 28.0, 2.0);
    let why = why.map(|why| layout(why, w::font(13.0), t.danger, 17.0, 0.0));
    let button = 32.0 + label.size().y + title.size().y;
    let high = (button + 36.0 + 16.0 + why.as_ref().map_or(0.0, |why| why.size().y + 8.0)).max(picture.y + 32.0).round();

    ui.add_space(16.0);
    let (rect, resp) = ui.allocate_exact_size(vec2(wide, high), Sense::hover());
    let reason = why.as_ref().map_or(String::new(), |why| format!(". {}", why.text()));
    resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, format!("{invites}: {name}{reason}")));
    let p = ui.painter();
    // The place of a message cuts the shadow off at the sides.
    let row = p.with_clip_rect(p.clip_rect().intersect(rect.expand2(vec2(0.0, 16.0))));
    row.add(Shadow { offset: [0, 0], blur: 8, spread: 0, color: Color32::from_black_alpha(128) }.as_shape(rect, 8));
    p.add(box_light(rect, 1.0));

    let half = rect.with_max_x(rect.left() + third + 32.0);
    let url = art::header(m.invite.app_id);
    if let Some(soft) = w::blurred_texture(ui, &url, half.size()) {
        // Steam blurs it by 30 points and lets it run into the right half.
        let inside = |d: f32| 1.0 / (1.0 + (-1.7 * d / 30.0).exp());
        let between = |at: f32, a: f32, b: f32| (inside(at - a) + inside(b - at) - 1.0).max(0.0);
        let mut mesh = s::shaded(rect, fine(rect), 8, 8.0, |at| Color32::WHITE.gamma_multiply(between(at.x, half.left(), half.right()) * between(at.y, half.top(), half.bottom())));
        mesh.texture_id = soft.id;
        for v in &mut mesh.vertices {
            v.uv = ((v.pos - half.min) / half.size()).to_pos2().clamp(pos2(0.0, 0.0), pos2(1.0, 1.0));
        }
        p.add(mesh);
    }
    let shown = Rect::from_center_size(half.center(), picture);
    p.add(Shadow { offset: [0, 4], blur: 12, spread: 0, color: Color32::from_black_alpha(136) }.as_shape(shown, 2));
    w::image_or_title(ui, t, shown, &url, name, CornerRadius::same(2));

    let mut at = pos2(half.right() + 16.0, rect.top() + 16.0);
    p.galley(at, label.clone(), WORDS);
    at.y += label.size().y;
    p.galley(at, title, Color32::WHITE);
    let when = t!("Invited at {time}", time = time_of_day(m.time)).to_uppercase();
    p.text(rect.max - vec2(8.0, 2.0), Align2::RIGHT_BOTTOM, when, w::font(10.0), hex(0x74859b).gamma_multiply(0.5));

    let words = p.layout_no_wrap(t!("Play Game").to_owned(), w::font(14.0), Color32::PLACEHOLDER);
    let green = Rect::from_min_size(pos2(at.x, rect.top() + button + 2.0), vec2(words.size().x.ceil().max(120.0) + 32.0, 32.0));
    let play = spot(ui, "play-game", green, t!("Play Game"));
    let k = over(ui, &play);
    s::sliding(p, green, hex(0x8ac329), hex(0x4a7a16), if play.is_pointer_button_down_on() { 0.4 } else { 0.25 * (1.0 - k) }, CornerRadius::same(2));
    s::galley(p, green.center(), Align::Center, words, w::mix(hex(0xdfe3e6), Color32::WHITE, k));
    s::focus(ui, &play, green, 2);

    if let Some(why) = why {
        p.galley(pos2(at.x, green.bottom() + 10.0), why, t.danger);
    }

    let cross = Rect::from_min_size(pos2(rect.right() - 20.0, rect.top() + 8.0), Vec2::splat(12.0));
    let close = spot(ui, "dismiss", cross, t!("Dismiss|steam"));
    glyphs::paint(ui, cross, glyphs::CLOSE, Color32::WHITE.gamma_multiply(0.5 + 0.5 * over(ui, &close)));
    s::focus(ui, &close, cross, SQUARE);
    ui.add_space(32.0);
    if hand(play).clicked() {
        return Some(true);
    }
    hand(close).clicked().then_some(false)
}

#[cfg(test)]
mod tests {
    use super::super::friends::bench::{Bench, friend, place};
    use super::*;
    use client::Errand;
    use egui::{Event, PointerButton};
    use model::PersonaState::Online;

    #[test]
    fn an_invitation_ends_by_time_by_an_answer_and_by_a_newer_one() {
        let seen = Seen { newest: 100, answered: 0, accepted: 0 };
        assert_eq!(seen.look(100, 100 + LASTS, true), Look::Card);
        assert_eq!(seen.look(100, 101 + LASTS, true), Look::Over);
        assert_eq!(seen.look(100, 100, false), Look::Over, "the friend plays something else");
        assert_eq!(seen.look(99, 100, true), Look::Over);
        assert_eq!(Seen { answered: 100, ..seen }.look(100, 100, true), Look::Over);
        let accepted = Seen { answered: 100, accepted: 100, ..seen };
        assert_eq!(accepted.look(100, 100, true), Look::Accepted);
        assert_eq!(accepted.look(100, 101 + LASTS, true), Look::Over);
        assert_eq!(Seen { newest: 200, ..accepted }.look(200, 200, true), Look::Card);
    }

    /// The invitations of Wren, who plays Portal 2.
    struct Stage {
        bench: Bench,
        invites: Vec<(GameInvite, SteamId, u64, bool)>,
        asked: Option<Action>,
    }

    impl Stage {
        fn new(invites: Vec<(GameInvite, SteamId, u64, bool)>) -> Self {
            let mut bench = Bench::new(&[friend(2, "Wren", Online, Some(620))]);
            bench.size = vec2(686.0, 700.0);
            Self { bench, invites, asked: None }
        }

        fn frame(&mut self, events: Vec<Event>) -> Vec<(String, Rect)> {
            let (invites, asked) = (&self.invites, &mut self.asked);
            self.bench.run(events, |ui, _, cx| {
                for (n, (invite, from, time, link)) in invites.iter().enumerate() {
                    ui.push_id(n, |ui| show(ui, cx.theme, cx.state, &Invited { invite, from: *from, to: "Wren".into(), time: *time, link: *link }, asked));
                }
            }).0
        }

        fn texts(&mut self) -> Vec<String> {
            (0..2).for_each(|_| _ = self.frame(vec![]));
            self.frame(vec![]).into_iter().map(|t| t.0.replace(SLOT, "*")).collect()
        }

        fn click(&mut self, at: egui::Pos2) {
            self.frame(vec![Event::PointerMoved(at)]);
            for pressed in [true, false] {
                self.frame(vec![Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Default::default() }]);
            }
        }
    }

    fn remote() -> GameInvite {
        GameInvite { app_id: 620, remoteplay: Some("a=1&b=2".into()), ..Default::default() }
    }

    #[test]
    fn the_card_hands_a_remote_play_invitation_to_steam() {
        let time = now() - 60;
        let mut stage = Stage::new(vec![(remote(), 2, time, false)]);
        stage.frame(vec![]);
        let texts = stage.frame(vec![]);
        place(&texts, "Wren wants to play over Remote Play Together");
        // The left half is a third of the card without its margins, and those. A
        // picture that is missing has the name on it too, before the title.
        let title = texts.iter().rfind(|t| t.0 == "Portal 2").unwrap().1;
        assert!((title.left() - (32.0 + 592.0 / 3.0 + 16.0)).abs() < 3.0, "{title}");
        stage.click(place(&texts, "Play Game").center());
        let path = "remoteplay/connect/2?appid=620&a=1&b=2".to_string();
        assert!(matches!(&stage.asked, Some(Action::HandOver(Errand::RemotePlay(p))) if *p == path), "{:?}", stage.asked);
        assert_eq!(stage.texts(), ["You said yes to *Portal 2 over Steam Remote Play"]);

        // My own, one for a game that Wren doesn't play, and a newer one.
        let other = GameInvite { app_id: 570, ..Default::default() };
        stage.invites.extend([(remote(), 1, time, false), (other.clone(), 2, time, false), (other, 2, time + 1, true)]);
        let texts = stage.texts();
        assert_eq!(texts[..3], ["Steam Remote Play: Wren wants to play *Portal 2 with you", "Steam Remote Play: you asked Wren to play *Portal 2", "Wren wants to play *Dota 2 with you"]);
        assert!(texts.contains(&"Wren invited you to play".to_string()), "a link needs nobody in the game: {texts:?}");
        assert_eq!(notice(&stage.bench.state, &remote(), 1, "Wren"), "Steam Remote Play: you asked Wren to play Portal 2");
        assert_eq!(notice(&stage.bench.state, &remote(), 2, "The crew"), "Steam Remote Play: Wren wants to play Portal 2 with you");
    }

    #[test]
    fn an_invitation_that_steam_did_not_get_can_be_taken_again() {
        let mut stage = Stage::new(vec![(remote(), 2, now() - 60, false)]);
        stage.frame(vec![]);
        let at = place(&stage.frame(vec![]), "Play Game").center();
        stage.click(at);
        let accepted = ["You said yes to *Portal 2 over Steam Remote Play"];
        assert_eq!(stage.texts(), accepted);

        let Some(Action::HandOver(Errand::RemotePlay(path))) = stage.asked.take() else { panic!("not handed over") };
        refused(&stage.bench.egui, &path, "Close your game first.".into());
        let texts = stage.texts();
        assert!(["Close your game first.", "Play Game", "Wren wants to play over Remote Play Together"].iter().all(|t| texts.contains(&t.to_string())), "{texts:?}");
        // The words have a place of their own below the button.
        let texts = stage.frame(vec![]);
        assert!(place(&texts, "Close your game first.").top() > place(&texts, "Play Game").bottom() + 5.0, "{texts:?}");

        // The next try takes the reason away.
        stage.click(at);
        assert!(matches!(&stage.asked, Some(Action::HandOver(Errand::RemotePlay(p))) if *p == path));
        assert_eq!(stage.texts(), accepted);
        // An accepted one goes out again from the menu of its game.
        stage.asked = None;
        stage.click(pos2(20.0, 9.0));
        let connect = place(&stage.frame(vec![]), "Connect").center();
        stage.click(connect);
        assert!(matches!(&stage.asked, Some(Action::HandOver(Errand::RemotePlay(p))) if *p == path), "{:?}", stage.asked);

        // One that is closed after a refusal is over.
        refused(&stage.bench.egui, &path, "Close your game first.".into());
        stage.texts();
        stage.click(pos2(656.0 - 14.0, 16.0 + 14.0));
        assert_eq!(stage.texts(), ["Steam Remote Play: Wren wants to play *Portal 2 with you"]);
    }

    #[test]
    fn games_that_are_not_in_the_library_are_asked_for() {
        let mut stage = Stage::new(vec![]);
        let state = &mut stage.bench.state;
        let message = |app_id| model::ChatMessage { invite: Some(GameInvite { app_id, ..Default::default() }), ..model::ChatMessage::new(2, 2, "", (1, 0)) };
        assert_eq!(nameless(state, &client::Event::History { friend: 2, messages: vec![message(620), message(9), model::ChatMessage::new(2, 2, "hi", (2, 0))] }), [9]);
        assert_eq!(nameless(state, &client::Event::Message(message(620))), [0; 0]);
        assert_eq!(notice(state, &GameInvite { app_id: 9, ..Default::default() }, 2, ""), "Wren wants to play Unreleased Game with you");
        state.apply(&client::Event::AppNames(vec![(9, "Nine".into())]));
        assert_eq!(nameless(state, &client::Event::Message(message(9))), [0; 0]);
    }

    #[test]
    fn an_ordinary_invitation_starts_the_game_and_can_be_closed() {
        let invite = GameInvite { app_id: 620, connect: "+connect_lobby 5".into(), ..Default::default() };
        let mut stage = Stage::new(vec![(invite, 2, now() - 60, false)]);
        stage.frame(vec![]);
        let texts = stage.frame(vec![]);
        place(&texts, "Wren invited you to play");
        stage.click(place(&texts, "Play Game").center());
        assert!(matches!(&stage.asked, Some(Action::JoinGame { app_id: 620, connect, .. }) if connect == "+connect_lobby 5"), "{:?}", stage.asked);

        stage.asked = None;
        stage.invites[0].2 += 1;
        stage.frame(vec![]);
        // The card is 656 wide, and the cross 14 from its corner.
        stage.click(pos2(656.0 - 14.0, 16.0 + 14.0));
        assert!(stage.asked.is_none());
        assert_eq!(stage.texts(), ["Wren wants to play *Portal 2 with you"]);
        // The sentence opens the menu of the game.
        stage.click(pos2(20.0, 9.0));
        let texts = stage.frame(vec![]);
        stage.click(place(&texts, "Store Page").center());
        assert!(matches!(&stage.asked, Some(Action::Navigate { page, arg: Some(arg) }) if page == "store" && arg == "app:620"), "{:?}", stage.asked);
    }
}
