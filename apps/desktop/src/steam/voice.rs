//! Voice chat: the button beside the field of a chat, the bar over the chat
//! with a friend, the voice channels of a group, the bar of the friends list,
//! and the questions about calls. There is no picture of a call; sizes and
//! colors come from the files of the Steam client.

use super::friends::{Ask, Cx, cut, hand, over, spot, tone};
use super::glyphs::{self, Glyph};
use super::{chat, friends, friends_menu as menu, voice_web as web};
use crate::app::SteamApp;
use crate::builtin::community::Sender;
use crate::builtin::group_chat::{ChatTarget, GroupModal, GroupUiState};
use crate::voice_keys::key_name;
use client::voice::ptt;
use client::{ChatRecipient, Command, State as Client};
use egui::{Align, Color32, CornerRadius, Event, Id, Key, Rect, Response, Role, Sense, Stroke, StrokeKind, Ui, UiBuilder, Vec2, ViewportId, WidgetInfo, pos2, vec2};
use extensions::Action;
use i18n::t;
use model::voice::{Call, CallLine, CallPhase, CallTarget, Participant, TalkMode, VoiceOp};
use model::{ChatGroup, ChatRoomChannel, Persona, PersonaState, Relationship, SteamId, account_to_steam_id, art, steam_id_to_account};
use ui::steam_style::{self as s, hex};
use ui::widgets as w;

const SQUARE: CornerRadius = CornerRadius::ZERO;
/// Glyphs of a call that is on.
const PALE: Color32 = hex(0xc8f1c2);
/// Under the pointer and while pressed.
const LIT: Color32 = hex(0x61fd97);
/// A microphone or speakers that are off.
const OFF: Color32 = hex(0xe64a35);
/// "Connecting…"
const LINKS: Color32 = hex(0x0ee720);
/// The answer to those who can't connect.
const HELP: &str = "https://help.steampowered.com/faqs/view/1E45-57ED-9153-7EF4";
/// The bar over the chat with a friend.
pub(super) const OVER_CHAT: f32 = 40.0;
/// Seconds after which a call says that it is still connecting.
const PATIENCE: f64 = 2.0;
/// Seconds without clicks after a call has begun or ended. Two clicks within half
/// a second are a double click on most desktops.
const SETTLES: f64 = 0.6;

/// What this view remembers between frames.
#[derive(Default)]
pub struct State {
    /// Whether Steam's voice chat was told of "Do Not Disturb", and what.
    pub told: Option<bool>,
    question: Option<(ViewportId, Question)>,
}

/// What voice chat asks or tells in a dialog.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Question {
    /// The chat of the call was closed. `again`: to say so the next time too.
    StillOn { again: bool },
    /// Aurora has left a call in which nobody else was.
    Left,
}

// ---------- what is on ----------

pub(super) fn with_friend(state: &Client, friend: SteamId) -> Option<&Call> {
    state.voice.call.as_ref().filter(|c| c.target == CallTarget::Friend(friend))
}

pub(super) fn in_group(state: &Client, id: u64) -> Option<&Call> {
    state.voice.call.as_ref().filter(|c| matches!(c.target, CallTarget::Room { group, .. } if group == id))
}

/// The chat to which the call belongs.
pub(super) fn chat_of(call: &Call) -> ChatTarget {
    match call.target {
        CallTarget::Friend(friend) => ChatTarget::Friend(friend),
        CallTarget::Room { group, .. } => ChatTarget::Group(group),
    }
}

/// Whether a friend calls and nobody has answered.
pub(super) fn calls(state: &Client, friend: SteamId) -> bool {
    state.voice.incoming.contains(&friend)
}

/// The name of what the call is with: a friend or a channel.
fn name(state: &Client, call: &Call) -> String {
    match call.target {
        CallTarget::Friend(friend) => state.persona(friend).display_name(),
        CallTarget::Room { group, room } => state.chat_groups.get(&group).and_then(|g| g.channel(room)).map_or_else(|| t!("Voice Channel").to_owned(), |r| room_name(r).to_owned()),
    }
}

fn room_name(room: &ChatRoomChannel) -> &str {
    if room.name.trim().is_empty() { t!("Voice Channel") } else { &room.name }
}

/// Why nobody can have a voice chat with this person, in Steam's words.
fn unreachable(state: &Client, p: &Persona) -> Option<String> {
    if state.friends.get(&p.steam_id) != Some(&Relationship::Friend) {
        Some(t!("No voice chat: {name} is not one of your friends.", name = p.display_name()))
    } else if p.state == PersonaState::Offline && !p.in_game() {
        Some(t!("No voice chat: {name} is offline at the moment.", name = p.display_name()))
    } else {
        None
    }
}

/// Since when a call connects.
fn since() -> Id {
    Id::unique("steam-voice-connecting")
}

/// "Connecting…" once it takes more than two seconds, "Reconnecting…" after a failure.
fn progress(ui: &Ui, call: &Call) -> Option<&'static str> {
    let id = since();
    if call.phase != CallPhase::Connecting {
        ui.data_mut(|d| d.remove::<f64>(id));
        return None;
    }
    let now = ui.input(|i| i.time);
    let left = PATIENCE - (now - ui.data_mut(|d| *d.get_temp_mut_or(id, now)));
    if call.again {
        return Some(t!("Reconnecting…|call"));
    }
    if left > 0.0 {
        ui.ctx().request_repaint_after(std::time::Duration::from_secs_f64(left));
    }
    (left <= 0.0).then_some(t!("Connecting…|call"))
}

// ---------- the buttons of a call ----------

/// Keeps the second click of a double click from what has come under the pointer
/// since the first: buttons move and change when a call begins or ends. To be
/// called on every frame after all that is in `rect`.
pub fn settle(ui: &Ui, state: &Client, rect: Rect) {
    let now = ui.input(|i| i.time);
    let on = (state.voice.call.as_ref().map(|c| c.target), state.voice.incoming.clone());
    let since = ui.data_mut(|d| {
        let last = d.get_temp_mut_or(Id::unique("steam-voice-settles"), (on.clone(), f64::NEG_INFINITY));
        if last.0 != on {
            *last = (on, now);
        }
        last.1
    });
    let left = since + SETTLES - now;
    if left > 0.0 {
        ui.interact(rect, ui.scope_id().with("voice-settles"), Sense::CLICK);
        ui.ctx().request_repaint_after(std::time::Duration::from_secs_f64(left));
    }
}

/// A click, but not one that a held key repeats.
pub fn chosen(ui: &Ui, resp: &Response) -> bool {
    resp.clicked() && !held(ui)
}

fn held(ui: &Ui) -> bool {
    ui.input(|i| i.events.iter().any(|e| matches!(e, Event::Key { key: Key::Enter | Key::Space, pressed: true, repeat: true, .. })))
}

/// A glyph to press, lit under the pointer.
fn button(ui: &Ui, id: &str, rect: Rect, glyph: Glyph, color: Color32, tip: &str) -> Response {
    let resp = spot(ui, id, rect, tip);
    ground(ui, &resp, rect);
    let at = Rect::from_center_size(rect.center(), Vec2::splat(24.0));
    let color = w::mix(color, Color32::WHITE.gamma_multiply(color.a() as f32 / 255.0), over(ui, &resp));
    glyphs::paint(ui, at.translate(vec2(1.5, 1.0)), glyph, Color32::from_black_alpha((color.a() as f32 * 0.4) as u8));
    glyphs::paint(ui, at, glyph, color);
    s::focus(ui, &resp, rect.shrink(1.0), SQUARE);
    s::tip_under(hand(resp), tip)
}

/// The light under a button of a call.
fn ground(ui: &Ui, resp: &Response, rect: Rect) {
    let k = over(ui, resp);
    let pressed = resp.is_pointer_button_down_on();
    if k > 0.0 {
        ui.painter().rect_filled(rect, SQUARE, LIT.gamma_multiply(if pressed { 0.5 } else { 0.3 * k }));
    }
}

/// The door out of a call. The arrow goes on a little under the pointer.
fn door(ui: &Ui, resp: &Response, at: Rect, color: Color32) {
    let k = over(ui, resp);
    glyphs::paint(ui, at, glyphs::DOOR, color);
    glyphs::paint(ui, at.translate(vec2(-2.0 * k, 0.0)), glyphs::ARROW_OUT, w::mix(color, Color32::WHITE, k));
}

/// What the key does to the microphone, with its name. `None`: it is open.
fn key(state: &Client) -> Option<(TalkMode, String)> {
    let settings = &state.voice_settings;
    let key = settings.key.as_ref().filter(|_| settings.mode != TalkMode::Open)?;
    Some((settings.mode, key_name(key)))
}

/// The key lets the microphone through at this moment.
fn key_open(ui: &Ui, mode: TalkMode) -> bool {
    // The key can be pressed in another program, which draws no frame here.
    ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
    ptt::held() == (mode == TalkMode::PushToTalk)
}

/// The buttons for the microphone and for the sound of the others. As in Steam,
/// who hears nobody is not heard either, and who wants to talk hears again.
fn mutes(ui: &Ui, state: &Client, client: &impl Sender, call: &Call, places: [Rect; 2], alpha: f32) {
    let send = |op| client.send(Command::Voice(op));
    let color = match key(state) {
        Some((mode, _)) if !key_open(ui, mode) => PALE.gamma_multiply(0.2),
        _ => PALE,
    };
    let (glyph, color, tip) = match (&call.mic_problem, call.muted) {
        (Some(why), _) => (glyphs::MICROPHONE_OFF, hex(0xff4433), i18n::tr_dyn(why)),
        (None, true) => (glyphs::MICROPHONE_OFF, color, t!("Unmute Microphone").to_owned()),
        (None, false) => (glyphs::MICROPHONE, color, t!("Mute Microphone").to_owned()),
    };
    if chosen(ui, &button(ui, "voice-microphone", places[0], glyph, color.gamma_multiply(alpha), &tip)) {
        if call.muted && call.deaf {
            send(VoiceOp::SetDeaf(false));
        }
        send(VoiceOp::SetMuted(!call.muted));
    }
    let (glyph, tip) = if call.deaf { (glyphs::HEADPHONES_OFF, t!("Enable Incoming Audio")) } else { (glyphs::HEADPHONES, t!("Disable Incoming Audio")) };
    let tip = call.speaker_problem.as_ref().map_or_else(|| tip.to_owned(), |why| i18n::tr_dyn(why));
    if chosen(ui, &button(ui, "voice-sound", places[1], glyph, PALE.gamma_multiply(alpha), &tip)) {
        if call.deaf == call.muted {
            send(VoiceOp::SetMuted(!call.muted));
        }
        send(VoiceOp::SetDeaf(!call.deaf));
    }
}

// ---------- beside the field ----------

/// The call that the button beside this field is about.
fn call_of<'a>(state: &'a Client, to: &ChatRecipient) -> Option<&'a Call> {
    match to {
        ChatRecipient::Friend(friend) => with_friend(state, *friend),
        ChatRecipient::Group { group_id, .. } => in_group(state, *group_id),
    }
}

/// How wide the hollow beside the field is: with a call it has two buttons more.
pub(super) fn beside_field(ui: &Ui, id: Id, state: &Client, to: &ChatRecipient) -> f32 {
    50.0 + 90.0 * ui.ctx().animate_bool_with_time(id.with("voice-on"), call_of(state, to).is_some(), 0.3)
}

/// The button that begins a voice chat or leaves it, in the hollow `rect`.
pub(super) fn toggle(ui: &mut Ui, id: Id, rect: Rect, state: &Client, client: &impl Sender, to: &ChatRecipient) {
    let call = call_of(state, to);
    let k = (rect.width() - 50.0) / 90.0;
    let mut inner = ui.new_child(UiBuilder::new().id_salt(id.with("voice")).max_rect(rect));
    inner.set_clip_rect(rect.intersect(ui.clip_rect()));
    let ui = &mut inner;
    ui.painter().rect_filled(rect, SQUARE, hex(0x1b1c20));
    if k > 0.0 {
        // The light comes in from the left.
        let light = rect.min + vec2(51.0 - 190.0 * (1.0 - k), 64.0);
        ui.painter().add(s::shaded(rect, 14, 6, 0.0, |at| w::mix(hex(0x1da834), hex(0x1b1c20), (at - light).length() / 128.0)));
    }
    chat::sunk(ui, rect);

    let place = Rect::from_min_size(rect.min + Vec2::splat(2.0), Vec2::splat(46.0));
    let glyph = Rect::from_center_size(place.center(), Vec2::splat(26.0));
    if let Some(call) = call {
        let resp = spot(ui, "voice-toggle", place, t!("Leave voice channel"));
        ui.painter().rect(place, SQUARE, hex(0x24272e).gamma_multiply(0.5), Stroke::new(1.0, hex(0x1b6329)), StrokeKind::Inside);
        ground(ui, &resp, place);
        door(ui, &resp, glyph, PALE);
        s::focus(ui, &resp, place, SQUARE);
        if chosen(ui, &s::tip_under(hand(resp), t!("Leave voice channel"))) {
            client.send(Command::Voice(VoiceOp::Leave));
        }
        let key = key(state);
        let high = if key.is_some() { 30.0 } else { 42.0 };
        let left = rect.left() - 32.0 * (1.0 - k);
        let places = [50.0, 96.0].map(|x| Rect::from_min_size(pos2(left + x, rect.top() + 4.0), vec2(42.0, high)));
        mutes(ui, state, client, call, places, k);
        if let Some((mode, name)) = key {
            let line = Rect::from_min_size(rect.min + vec2(49.0, 33.0), vec2(87.0, 14.0));
            ui.painter().rect_filled(line, SQUARE, Color32::from_black_alpha(0x55));
            let words = cut(ui, &name, w::font(10.0), line.width() - 4.0);
            s::galley(ui.painter(), line.center(), Align::Center, words, if key_open(ui, mode) { PALE } else { hex(0x74c069) });
            ui.interact(line, id.with("voice-key"), Sense::hover()).on_hover_text(press_to(mode, &name));
        }
        return;
    }

    // First why this friend can't be called, then why nobody can.
    let way = web::way(state);
    let refused = match to {
        ChatRecipient::Friend(friend) => unreachable(state, &state.persona(*friend)),
        ChatRecipient::Group { .. } => None,
    };
    let refused = refused.or_else(|| web::help(&way).filter(|_| way == web::Way::None));
    if let Some(why) = refused {
        let resp = spot(ui, "voice-toggle", place, &why);
        ui.painter().rect_filled(place, SQUARE, hex(0x2c3036).gamma_multiply(0.2));
        glyphs::paint(ui, glyph, glyphs::VOICE, hex(0x8492a4).gamma_multiply(0.2));
        resp.on_hover_text(why);
        return;
    }
    let rooms: Vec<&ChatRoomChannel> = match to {
        ChatRecipient::Group { group_id, .. } => state.chat_groups.get(group_id).into_iter().flat_map(|g| g.voice_channels()).collect(),
        ChatRecipient::Friend(_) => Vec::new(),
    };
    let tip = match (to, rooms.len()) {
        (ChatRecipient::Friend(_), _) => t!("Send a voice request"),
        (_, 0) => t!("Create a voice channel"),
        (_, 1) => t!("Join voice channel"),
        _ => t!("Join one of the voice channels"),
    };
    let resp = spot(ui, "voice-toggle", place, tip);
    let lit = over(ui, &resp);
    ui.painter().rect_filled(place, SQUARE, w::mix(hex(0x2c3036), hex(0x3d424b), lit));
    glyphs::paint(ui, glyph, glyphs::VOICE, w::mix(hex(0x8492a4), Color32::WHITE, lit));
    s::focus(ui, &resp, place, SQUARE);
    let resp = hand(resp).on_hover_ui(|ui| {
        ui.label(tip);
        if let Some(help) = web::help(&way) {
            ui.label(help);
        }
    });
    let op = match to {
        ChatRecipient::Friend(friend) => VoiceOp::CallFriend(*friend),
        ChatRecipient::Group { group_id, .. } if rooms.len() > 1 && way == web::Way::Call => {
            menu::under(&resp, egui::RectAlign::TOP_END, |rows| {
                for room in &rooms {
                    if rows.item(room_name(room)) {
                        client.send(Command::Voice(VoiceOp::JoinRoom { group: *group_id, room: room.id }));
                    }
                }
            });
            return;
        }
        ChatRecipient::Group { group_id, .. } => match rooms.first() {
            Some(room) => VoiceOp::JoinRoom { group: *group_id, room: room.id },
            None => VoiceOp::NewRoom { group: *group_id },
        },
    };
    if chosen(ui, &resp) {
        web::begin(ui.ctx(), state, client, op);
    }
}

/// What the key is for.
fn press_to(mode: TalkMode, key: &str) -> String {
    if mode == TalkMode::PushToMute { t!("Push {key} to mute", key = key) } else { t!("Push {key} to talk", key = key) }
}

// ---------- over the chat with a friend ----------

/// How much of the bar over the chat with this friend shows, 0 to 1.
pub(super) fn over_chat(ui: &Ui, id: Id, state: &Client, friend: SteamId) -> f32 {
    ui.ctx().animate_bool_with_time(id.with("voice-over-chat"), with_friend(state, friend).is_some() || calls(state, friend), 0.3)
}

/// A button of the bar, with light from the left to the right. The colors are
/// those at rest, under the pointer and while pressed. Steam has none for a
/// "Decline" that is pressed.
fn wide_button(ui: &Ui, id: &str, label: &str, at: egui::Pos2, [rest, lit, pressed]: [[u32; 2]; 3]) -> Response {
    let words = ui.painter().layout_no_wrap(label.to_owned(), w::font(13.0), Color32::WHITE);
    let rect = Rect::from_min_size(at, vec2((words.size().x + 32.0).ceil(), 32.0));
    let resp = hand(spot(ui, id, rect, label));
    let k = over(ui, &resp);
    let [a, b] = if resp.is_pointer_button_down_on() { pressed.map(hex) } else { [0, 1].map(|n| w::mix(hex(rest[n]), hex(lit[n]), k)) };
    ui.painter().add(egui::Shadow { offset: [1, 2], blur: 18, spread: 0, color: Color32::from_black_alpha(0x4d) }.as_shape(rect, 3));
    w::gradient_rounded(ui.painter(), rect, a, b, true, CornerRadius::same(3));
    s::galley(ui.painter(), rect.center(), Align::Center, words, Color32::WHITE);
    s::focus(ui, &resp, rect, 3);
    resp
}

const GREEN: [[u32; 2]; 3] = [[0x12a123, 0x10ce4f], [0x13ae26, 0x16f72d], [0x0b6416, 0x0ead1e]];
const RED: [[u32; 2]; 3] = [[0xda3d23, 0xd92b00], [0xee4723, 0xed3500], [0xee4723, 0xed3500]];

/// The picture of somebody in a call. The line beside it is as long as their
/// voice is loud. `None`: the place of somebody who is not there yet.
fn face(ui: &Ui, rect: Rect, p: Option<&Persona>, in_call: Option<&Participant>, dim: f32) {
    let paint = ui.painter();
    match p {
        Some(p) if w::paint_cover(ui, rect, &art::avatar(p.avatar_hash.as_deref()), SQUARE) => {}
        Some(_) => _ = paint.rect_filled(rect, SQUARE, s::MENU),
        None => _ = paint.rect_filled(rect, 2, Color32::from_black_alpha(0x22)),
    }
    if dim > 0.0 {
        paint.rect_filled(rect, SQUARE, Color32::from_black_alpha((dim * 255.0) as u8));
    }
    let (Some(p), Some(one)) = (p, in_call) else { return };
    let k = ui.ctx().animate_value_with_time(Id::unique(("steam-voice-loud", ui.layer_id(), p.steam_id, rect.width() as i32)), one.loud as f32 / 100.0, 0.1);
    if k > 0.01 {
        // Whoever talks is brighter too.
        paint.rect_filled(rect, SQUARE, Color32::from_white_alpha(36));
        let line = Rect::from_min_max(pos2(rect.right(), rect.bottom() - rect.height() * k), rect.right_bottom() + vec2(2.0, 0.0));
        paint.rect_filled(line, SQUARE, tone(p).bar.unwrap_or(hex(0x6dcff6)));
    }
}

/// The bar over the chat with a friend while there is a call with them, or while
/// they call. What it returns are the friend with the place of the picture, and
/// a page to open.
pub(super) fn friend_bar(ui: &mut Ui, rect: Rect, state: &Client, client: &impl Sender, friend: SteamId, k: f32) -> (Option<(Persona, Response)>, Option<Action>) {
    let mut inner = ui.new_child(UiBuilder::new().id_salt(("steam-voice-bar", friend)).max_rect(rect));
    inner.set_clip_rect(rect.with_max_y(rect.top() + OVER_CHAT * k).intersect(ui.clip_rect()));
    inner.set_opacity(k);
    let ui = &mut inner;
    let paint = ui.painter();
    paint.rect_filled(rect, SQUARE, hex(0x393e45));
    let (call, calls) = (with_friend(state, friend), calls(state, friend));
    // Both have taken the call.
    let both = call.is_some_and(|c| c.agreed && !c.left);
    if both {
        let light = rect.min + vec2(rect.width() * 0.1, rect.height() / 2.0);
        let reach = vec2(rect.width() * 0.64, 124.0);
        paint.add(s::shaded(rect, 24, 2, 0.0, |at| hex(0x1c9331).gamma_multiply(0.5 * (1.0 - ((at - light) / reach).length() / 0.7).max(0.0))));
    }
    w::gradient(paint, rect.with_max_y(rect.top() + 4.0), Color32::from_black_alpha(0x40), Color32::TRANSPARENT, false);
    if call.is_none() && !calls {
        // It folds up.
        return (None, None);
    }

    let mut page = None;
    let cog = Rect::from_center_size(pos2(rect.left() + 23.0, rect.center().y), Vec2::splat(26.0));
    let resp = spot(ui, "voice-settings", cog, t!("Manage voice settings"));
    glyphs::paint(ui, cog.shrink(3.0), glyphs::COG, w::mix(hex(0x7c858a), hex(0xc5d0d4), over(ui, &resp)));
    s::focus(ui, &resp, cog, 2);
    if s::tip_under(hand(resp), t!("Manage voice settings")).clicked() {
        page = Some(Action::Navigate { page: "settings".into(), arg: Some("voice".into()) });
    }

    let send = |op| client.send(Command::Voice(op));
    let mut x = rect.left() + 46.0;
    let y = rect.top() + 4.0;
    let label = if both { t!("Stop Talking") } else if call.is_some() { t!("End Voice Chat") } else { t!("Start Talking") };
    let main = wide_button(ui, "voice-main", label, pos2(x, y), GREEN);
    x = main.rect.right() + 8.0;
    if chosen(ui, &main) {
        send(if call.is_some() { VoiceOp::Leave } else { VoiceOp::Accept(friend) });
    }
    if call.is_none() {
        let no = wide_button(ui, "voice-decline", t!("Decline"), pos2(x, y), RED);
        x = no.rect.right() + 8.0;
        if chosen(ui, &no) {
            send(VoiceOp::Decline(friend));
        }
    }

    let p = state.persona(friend);
    let me = state.persona(state.steam_id);
    let there = |id: SteamId| call.and_then(|c| c.people.iter().find(|one| one.steam_id == id));
    // Whoever began the call stands first.
    let mine = call.is_some_and(|c| c.mine);
    let mut theirs = None;
    let end = rect.right() - if both { 8.0 } else { 56.0 };
    for own in [mine, !mine] {
        // In a narrow window the round button would lie on them.
        if x + 36.0 > end {
            break;
        }
        let at = Rect::from_min_size(pos2(x, rect.top() + 1.0), Vec2::splat(36.0));
        x += 44.0;
        if own {
            let connects = call.is_some_and(|c| c.phase == CallPhase::Connecting);
            face(ui, at, call.map(|_| &me), there(me.steam_id), if connects { 0.6 } else { 0.0 });
            if connects {
                s::busy_ring(ui, at.center(), 6.0, 2.0);
            }
        } else {
            face(ui, at, (both || calls).then_some(&p), there(friend), 0.0);
        }
        let empty = if own { call.is_none() } else { !both && !calls };
        paint_edge(ui, at, both);
        if own && empty {
            let resp = hand(ui.interact(at, ui.scope_id().with("voice-place"), Sense::click()));
            ui.painter().rect_filled(at, 2, hex(0x88ffaa).gamma_multiply(0.13 * over(ui, &resp)));
            if chosen(ui, &resp) {
                send(VoiceOp::Accept(friend));
            }
        } else if !own && !empty {
            let resp = ui.interact(at, ui.scope_id().with("voice-friend"), Sense::click());
            resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, p.display_name()));
            theirs = Some((p.clone(), resp));
        }
    }

    let name = p.display_name();
    let progress = call.and_then(|c| progress(ui, c));
    let connected = call.is_some_and(|c| c.phase == CallPhase::InCall);
    let (words, color, link) = if call.is_some() && !both {
        (t!("Waiting for {name} to join", name = name), hex(0xc1c6cf), false)
    } else if call.is_none() {
        (t!("{name} wants to talk with you by voice", name = name), hex(0xc1c6cf), false)
    } else if !connected {
        (progress.unwrap_or_default().to_owned(), LINKS, true)
    } else if there(friend).is_none() {
        (t!("Waiting on {name} to connect…", name = name), LINKS, true)
    } else {
        (t!("Voice chatting with {name}", name = name), hex(0x87dfa3), false)
    };
    // Three dots alone tell nothing.
    let words = cut(ui, if end - x < 24.0 { "" } else { &words }, w::font(12.0), (end - x).max(0.0));
    let at = s::galley(ui.painter(), pos2(x, rect.center().y), Align::Min, words, color);
    if link && at.width() > 0.0 {
        help_link(ui, at);
    }

    if !both {
        let tip = if call.is_some() { t!("End Voice Chat") } else { t!("Decline") };
        let round = Rect::from_min_size(pos2(rect.right() - 48.0, y), Vec2::splat(32.0));
        let resp = spot(ui, "voice-close", round, tip);
        let k = over(ui, &resp);
        ui.painter().circle_filled(round.center(), 16.0, w::mix(hex(0x222222), hex(0x555555), k));
        glyphs::paint(ui, round.shrink(9.0), glyphs::CLOSE, w::mix(hex(0xcccccc), Color32::WHITE, k));
        s::focus(ui, &resp, round, 16);
        if chosen(ui, &s::tip_under(hand(resp), tip)) {
            send(if call.is_some() { VoiceOp::Leave } else { VoiceOp::Decline(friend) });
        }
    }
    (theirs, page)
}

/// The edge of the pictures in that bar: a shadow inside and a light line under them.
fn paint_edge(ui: &Ui, rect: Rect, green: bool) {
    let light = if green { hex(0x41bd79).gamma_multiply(0.3) } else { Color32::from_white_alpha(0x88) };
    ui.painter().rect_filled(rect.with_min_y(rect.bottom() - 1.0), SQUARE, light);
    w::gradient(ui.painter(), rect.with_max_y(rect.top() + 4.0), Color32::from_black_alpha(140), Color32::TRANSPARENT, false);
    w::gradient(ui.painter(), rect.with_max_x(rect.left() + 4.0), Color32::from_black_alpha(140), Color32::TRANSPARENT, true);
}

/// Steam's page for those whose call does not connect.
fn help_link(ui: &Ui, at: Rect) {
    let resp = ui.interact(at, ui.scope_id().with("voice-help"), Sense::click());
    resp.widget_info(|| WidgetInfo::labeled(Role::Link, true, t!("What to do when Voice Chat does not connect")));
    s::focus(ui, &resp, at, 2);
    if s::tip_under(hand(resp), t!("What to do when Voice Chat does not connect")).clicked() {
        crate::links::open_http(HELP);
    }
}

/// What the history of a chat says about a call.
pub(super) fn told(state: &Client, friend: SteamId, line: CallLine) -> String {
    let name = |id: SteamId| state.persona(id).display_name();
    match line {
        CallLine::Calls => t!("{name} started a voice chat. {me} has not joined yet.", name = name(friend), me = name(state.steam_id)),
        CallLine::Called => t!("{name} started a voice chat. {me} has not joined yet.", name = name(state.steam_id), me = name(friend)),
        CallLine::EndedBy(who) => t!("{name} has ended voice chat.", name = name(who)),
        CallLine::Ended => t!("The voice chat has ended.").into(),
    }
}

/// The microphone on the tab of the chat with the call. Its light lies on the
/// tab in front.
pub(super) fn on_tab(ui: &Ui, tab: Rect, call: &Call, front: bool) {
    let place = Rect::from_min_size(tab.min - vec2(0.0, 1.0), vec2(40.0, tab.height() + 1.0));
    if front {
        let light = place.min + vec2(14.0, 20.0);
        let k = if call.muted { 0.35 } else { 1.0 };
        ui.painter().add(s::shaded(place, 10, 10, 0.0, |at| {
            let d = ((at - light) / vec2(26.0, 23.0)).length() / 1.41;
            hex(0x7af55b).gamma_multiply(k * if d < 0.3 { 1.0 - 0.7 * d / 0.3 } else { 0.3 * (1.0 - (d - 0.3) / 0.4).max(0.0) })
        }));
    }
    let (glyph, tip) = if call.muted { (glyphs::MICROPHONE_OFF, t!("Microphone is muted")) } else { (glyphs::MICROPHONE, t!("Microphone is active")) };
    let at = Rect::from_center_size(pos2(tab.left() + 14.0, tab.center().y), Vec2::splat(16.0));
    glyphs::paint(ui, at, glyph, if front { Color32::WHITE } else { hex(0xa4ff3a) });
    s::tip_under(ui.interact(at, ui.scope_id().with("voice-on-tab"), Sense::hover()), tip);
}

// ---------- the voice channels of a group ----------

/// The title over the voice channels. Whoever is in the group may make one, and
/// is in it at once.
pub(super) fn add_channel(ui: &mut Ui, state: &Client, client: &impl Sender, group: u64) {
    let way = web::way(state);
    let tip = [Some(t!("Create new voice channel").to_owned()), web::help(&way)].into_iter().flatten().collect::<Vec<_>>().join("\n");
    if chat::channel_title(ui, t!("Add Voice Channel"), &tip, way != web::Way::None) && !held(ui) {
        web::begin(ui.ctx(), state, client, VoiceOp::NewRoom { group });
    }
}

fn has_friends(state: &Client, room: &ChatRoomChannel) -> bool {
    room.members_in_voice.iter().any(|m| state.friends.get(&account_to_steam_id(*m)) == Some(&Relationship::Friend))
}

/// Whether I am in this channel.
pub fn joined(state: &Client, group: u64, room: u64) -> bool {
    state.voice.call.as_ref().is_some_and(|c| c.target == CallTarget::Room { group, room })
}

/// Who is in a channel, as Steam lists them for the group. I am there from the
/// moment I join.
fn people_in(state: &Client, g: &ChatGroup, room: &ChatRoomChannel) -> Vec<SteamId> {
    let mut there: Vec<SteamId> = room.members_in_voice.iter().map(|m| account_to_steam_id(*m)).collect();
    if joined(state, g.id, room.id) && !there.contains(&state.steam_id) {
        there.push(state.steam_id);
    }
    there
}

/// The space over a channel and under it.
fn around(on: bool, in_list: bool) -> (f32, f32) {
    if on && !in_list { (10.0, 12.0) } else { (2.0, 4.0) }
}

/// The height of a channel with the space around it.
pub(super) fn channel_high(state: &Client, g: &ChatGroup, room: &ChatRoomChannel, in_list: bool) -> f32 {
    let (there, on) = (people_in(state, g, room).len(), joined(state, g.id, room.id));
    let rows = 32.0 * there as f32 + if there == 0 { 0.0 } else { 6.0 };
    let (before, after) = around(on, in_list);
    before + 26.0 + rows + if !on { 3.0 } else if there == 1 { 24.0 + 32.0 } else { 32.0 } + after
}

/// A voice channel with the people in it. A click joins it. What is asked for in
/// its menu goes to `ui_state`. Returns the people with their places. `in_list`:
/// under a group in the friends list, where it is smaller.
pub(super) fn channel(ui: &mut Ui, state: &Client, client: &impl Sender, g: &ChatGroup, room: &ChatRoomChannel, ui_state: &mut GroupUiState, in_list: bool) -> Vec<(Persona, Response)> {
    let call = state.voice.call.as_ref().filter(|_| joined(state, g.id, room.id));
    let can_manage = g.effective_permissions(steam_id_to_account(state.steam_id)).can_create_rename_delete_channel;
    let on = call.is_some();
    let there = people_in(state, g, room);
    let alone = on && there.len() == 1;
    let rows = 32.0 * there.len() as f32 + if there.is_empty() { 0.0 } else { 6.0 };
    let (before, after) = around(on, in_list);
    let high = channel_high(state, g, room, in_list) - before - after;
    ui.add_space(before);
    let (all, _) = ui.allocate_exact_size(vec2(ui.available_width(), high), Sense::hover());
    ui.add_space(after);
    let left = if in_list { 48.0 } else if on { 0.0 } else { 2.0 };
    let wide = if on { chat::CHANNELS_WIDE } else { chat::CHANNELS_WIDE - 6.0 };
    let rect = Rect::from_min_size(all.min + vec2(left, 0.0), vec2(wide.min(all.width() - left), high));
    let mut people = Vec::new();
    let id = ui.scope_id().with(("voice-channel", room.id));
    let resp = ui.interact(rect, id, Sense::click());
    let title = room_name(room);
    resp.widget_info(|| WidgetInfo::selected(Role::Button, true, on, title));
    friends::follow_keyboard(ui, &resp);
    if on && in_list {
        ui.painter().add(egui::Shadow { offset: [0, 2], blur: 12, spread: 0, color: Color32::from_black_alpha(0xaa) }.as_shape(rect, 3));
    }
    let mut inner = ui.new_child(UiBuilder::new().id_salt(id).max_rect(rect));
    inner.set_clip_rect(rect.intersect(ui.clip_rect()));
    let ui = &mut inner;
    let lit = ui.rect_contains_pointer(rect);
    if on {
        ui.painter().rect_filled(rect, 2, hex(0x3a3e46));
        let light = Rect::from_min_size(rect.min, vec2(94.0, 64.0)).intersect(rect);
        ui.painter().add(s::shaded(light, 12, 8, 0.0, |at| {
            let d = ((at - rect.min - vec2(24.0, 10.0)) / vec2(99.0, 76.0)).length();
            hex(0x7af55b).gamma_multiply(0.5 * (1.0 - d / 0.7).max(0.0).powf(1.5))
        }));
    } else if in_list {
        if lit {
            ui.painter().rect_filled(rect, 2, hex(0x17191d).gamma_multiply(0.5));
        }
    } else {
        ui.painter().rect(rect, 2, if lit { hex(0x17191d) } else { Color32::TRANSPARENT }, Stroke::new(0.5, hex(0x374752).gamma_multiply(0.5)), StrokeKind::Inside);
        if lit {
            chat::sunk(ui, rect);
        }
    }
    let y = rect.top() + 13.0;
    let color = if on || lit { Color32::WHITE } else { hex(0x686e73) };
    glyphs::paint(ui, Rect::from_center_size(pos2(rect.left() + 20.0, y), Vec2::splat(if in_list { 18.0 } else { 20.0 })), glyphs::VOICE, color);
    let arrow = Rect::from_center_size(pos2(rect.right() - 16.0, y), vec2(24.0, 24.0));
    let mut job = egui::text::LayoutJob::single_section(title.to_owned(), egui::TextFormat { italics: room.name.trim().is_empty(), ..egui::TextFormat::simple(w::font(if in_list { 12.0 } else { 14.0 }), color) });
    job.wrap = egui::text::TextWrapping::truncate_at_width(arrow.left() - rect.left() - 34.0);
    let words = ui.painter().layout_job(job);
    s::galley(ui.painter(), pos2(rect.left() + 34.0, y), Align::Min, words, color);

    for (n, who) in there.iter().enumerate() {
        let row = Rect::from_min_size(pos2(rect.left(), rect.top() + 26.0 + 32.0 * n as f32), vec2(rect.width(), 32.0));
        let one = call.and_then(|c| c.people.iter().find(|p| p.steam_id == *who));
        let p = state.persona(*who);
        let resp = member(ui, row, &p, one, call, *who == state.steam_id, in_list);
        if chosen(ui, &resp) && !on {
            web::begin(ui.ctx(), state, client, VoiceOp::JoinRoom { group: g.id, room: room.id });
        }
        people.push((p, resp));
    }
    if alone {
        let y = rect.top() + 26.0 + rows + 12.0;
        let words = cut(ui, t!("You are alone in this voice channel"), w::font(10.0), rect.width() - 20.0);
        s::galley(ui.painter(), pos2(rect.left() + 12.0, y), Align::Min, words, hex(0x5f6f79));
    }
    if let Some(call) = call {
        // Steam has the microphone and the sound beside the field only.
        let bar = rect.with_min_y(rect.bottom() - 28.0);
        ui.painter().rect_filled(bar, SQUARE, Color32::from_black_alpha(0x44));
        if let Some(words) = progress(ui, call) {
            s::line(ui.painter(), pos2(bar.left() + 12.0, bar.center().y), Align::Min, words, w::font(10.0), LINKS);
        }
        let out = Rect::from_min_size(pos2(bar.right() - 29.0, bar.top() + 2.0), vec2(28.0, 24.0));
        let leave = spot(ui, "voice-leave", out, t!("Leave Voice Chat"));
        friends::follow_keyboard(ui, &leave);
        ground(ui, &leave, out);
        door(ui, &leave, Rect::from_center_size(out.center(), Vec2::splat(18.0)), hex(0x9198a1));
        s::focus(ui, &leave, out, SQUARE);
        if chosen(ui, &s::tip_under(hand(leave), t!("Leave Voice Chat"))) {
            client.send(Command::Voice(VoiceOp::Leave));
        }
    }

    let mut entries = |rows: &mut menu::Rows| {
        let unnamed = room.name.trim().is_empty();
        if rows.item(t!("Invite Friend to Voice")) {
            ui_state.modal = Some(GroupModal::invite(g.id, Some(room.id)));
        }
        if can_manage && rows.item(if unnamed { t!("Save Voice Channel") } else { t!("Rename Channel|steam") }) {
            ui_state.modal = Some(GroupModal::RenameChannel { group_id: g.id, chat_id: room.id, name: room.name.trim().to_owned() });
        }
        if can_manage && rows.item(t!("Delete Channel|steam")) {
            ui_state.modal = Some(GroupModal::ConfirmDeleteChannel { group_id: g.id, chat_id: room.id });
        }
    };
    if on {
        let options = spot(ui, "voice-options", arrow, t!("Channel Options"));
        s::arrow_down(ui.painter(), arrow.center(), w::mix(hex(0x9198a1), Color32::WHITE, over(ui, &options)));
        s::focus(ui, &options, arrow, 2);
        menu::under(&s::tip_under(hand(options), t!("Channel Options")), egui::RectAlign::BOTTOM_END, &mut entries);
    }
    s::focus(ui, &resp, rect.shrink(1.0), 2);
    menu::plain(&resp, entries);
    if on {
        return people;
    }
    let way = web::way(state);
    let resp = if way == web::Way::None { resp } else { hand(resp) };
    let resp = if let Some(help) = web::help(&way) { resp.on_hover_text(help) } else { resp };
    if chosen(ui, &resp) {
        web::begin(ui.ctx(), state, client, VoiceOp::JoinRoom { group: g.id, room: room.id });
    }
    people
}

/// Somebody in a voice channel, 32 points high.
fn member(ui: &Ui, row: Rect, p: &Persona, one: Option<&Participant>, call: Option<&Call>, me: bool, in_list: bool) -> Response {
    let resp = ui.interact(row, ui.scope_id().with(("in-voice", p.steam_id)), Sense::click());
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, p.display_name()));
    friends::follow_keyboard(ui, &resp);
    // In a channel where I am not, everybody is darker.
    let dim = if call.is_some() { 0.0 } else { 0.3 };
    let y = row.center().y;
    let at = Rect::from_center_size(pos2(row.left() + 24.0, y), Vec2::splat(24.0));
    face(ui, at, Some(p), one, dim);
    // My own state is known before Steam tells it.
    let (muted, deaf, no_mic) = match (me, call, one) {
        (true, Some(c), _) => (c.muted, c.deaf, c.mic_problem.is_some()),
        (_, _, Some(o)) => (o.muted, o.deaf, o.no_mic),
        _ => (false, false, false),
    };
    let mark = if deaf {
        Some((glyphs::HEADPHONES_OFF, OFF, if me { t!("You have the sound of this channel off") } else { t!("This user has the sound of this channel off") }))
    } else if no_mic {
        Some((glyphs::MICROPHONE_OFF, hex(0xff6f43), t!("User has no microphone connected")))
    } else if muted {
        Some((glyphs::MICROPHONE_OFF, OFF, if me { t!("You muted your microphone") } else { t!("User muted their microphone") }))
    } else {
        None
    };
    let mut end = row.right() - 6.0;
    if let Some((glyph, color, tip)) = mark.filter(|_| !in_list) {
        let at = Rect::from_center_size(pos2(end - 10.0, y), Vec2::splat(16.0));
        glyphs::paint(ui, at, glyph, color.gamma_multiply(0.6));
        ui.interact(at, resp.id.with("mark"), Sense::hover()).on_hover_text(tip);
        end -= 22.0;
    }
    let words = friends::name_line(ui, p, w::font(13.0), tone(p).name.gamma_multiply(1.0 - dim), end - at.right() - 10.0);
    s::galley(ui.painter(), pos2(at.right() + 10.0, y), Align::Min, words, tone(p).name);
    s::focus(ui, &resp, row.shrink(1.0), SQUARE);
    resp
}

// ---------- the friends list ----------

/// The height of the bar under one's own name while a call is on.
pub(super) fn in_list(ui: &Ui, state: &Client) -> f32 {
    let high = state.voice.call.as_ref().map_or(0.0, |_| if key(state).is_some() { 58.0 } else { 44.0 });
    ui.ctx().animate_value_with_time(Id::unique("steam-voice-in-list"), high, 0.32)
}

/// The bar of the friends list, and the same in the question about a closed
/// chat. True for a click on the name.
fn bar(ui: &mut Ui, rect: Rect, state: &Client, client: &impl Sender, call: &Call) -> bool {
    let mut inner = ui.new_child(UiBuilder::new().id_salt("steam-voice-in-list").max_rect(rect));
    inner.set_clip_rect(rect.intersect(ui.clip_rect()));
    let ui = &mut inner;
    let p = ui.painter();
    p.rect_filled(rect, SQUARE, hex(0x1c232c));
    p.rect_filled(rect, SQUARE, hex(0x42e458).gamma_multiply(0.12));
    let light = Rect::from_min_size(rect.min, vec2(200.0, 64.0)).intersect(rect);
    p.add(s::shaded(light, 14, 6, 0.0, |at| {
        let d = ((at - rect.min - vec2(24.0, 10.0)) / vec2(249.0, 76.0)).length();
        hex(0x7af55b).gamma_multiply(0.3 * (1.0 - d / 0.7).max(0.0).powf(1.3))
    }));
    for y in [rect.top(), rect.bottom() - 1.0] {
        let line = Rect::from_min_size(pos2(rect.left(), y), vec2(rect.width(), 1.0));
        let (first, second) = line.split_left_right_at_fraction(0.5);
        let middle = hex(0x78db86).gamma_multiply(0.25);
        w::gradient(p, first, hex(0x4eff66).gamma_multiply(0.8), middle, true);
        w::gradient(p, second, middle, hex(0x78db86).gamma_multiply(0.15), true);
    }

    // Three buttons at the right: the microphone, the sound, the way out.
    let place = |n: f32| Rect::from_min_size(pos2(rect.right() - 3.0 - 42.0 - 46.0 * n, rect.top() + 1.0), Vec2::splat(42.0));
    mutes(ui, state, client, call, [place(2.0), place(1.0)], 1.0);
    let out = spot(ui, "voice-leave", place(0.0), t!("Leave Voice Chat"));
    ground(ui, &out, out.rect);
    door(ui, &out, Rect::from_center_size(out.rect.center(), Vec2::splat(26.0)), PALE);
    s::focus(ui, &out, out.rect.shrink(1.0), SQUARE);
    if chosen(ui, &s::tip_under(hand(out), t!("Leave Voice Chat"))) {
        client.send(Command::Voice(VoiceOp::Leave));
    }

    let left = rect.left() + 12.0;
    let room = place(2.0).left() - left - 6.0;
    let title = s::capitals(ui.painter(), t!("VOICE CHAT:"), w::font(10.0), 2.0, hex(0x76d483));
    s::galley(&ui.painter().with_clip_rect(rect.with_max_x(left + room).intersect(ui.clip_rect())), pos2(left, rect.top() + 12.0), Align::Min, title, hex(0x76d483));
    let title = name(state, call);
    let words = cut(ui, &title, w::font(12.0), room);
    let at = Rect::from_min_size(pos2(left, rect.top() + 18.0), vec2(words.size().x, 18.0));
    let resp = spot(ui, "voice-name", at, &title);
    s::galley(ui.painter(), pos2(left, at.center().y), Align::Min, words, w::mix(hex(0xa7d4ad), Color32::WHITE, over(ui, &resp)));
    s::focus(ui, &resp, at, 2);
    if let Some(words) = progress(ui, call) {
        let words = ui.painter().layout_no_wrap(words.to_owned(), w::font(10.0), LINKS);
        let at = Rect::from_min_size(pos2(rect.right() - 6.0 - words.size().x, rect.top() + 30.0), words.size());
        ui.painter().galley(at.min, words, LINKS);
        help_link(ui, at);
    }
    if let Some((mode, name)) = key(state) {
        let words = cut(ui, &press_to(mode, &name), w::font(11.0), rect.width() - 20.0);
        s::galley(ui.painter(), pos2(rect.right() - 8.0, rect.top() + 49.0), Align::Max, words, if key_open(ui, mode) { PALE } else { hex(0x74c069) });
    }
    hand(resp).clicked()
}

/// The channels of a group that the friends list shows under it: all of them
/// when it is `open`, or else the one in which I am.
pub(super) fn under_group<'a>(state: &'a Client, g: &'a ChatGroup, open: bool) -> impl Iterator<Item = &'a ChatRoomChannel> {
    g.voice_channels().filter(move |r| open || joined(state, g.id, r.id))
}

/// The people of each channel in which there are friends, but not I. The friends
/// come first.
pub(super) fn faces(state: &Client, g: &ChatGroup) -> Vec<Vec<(Persona, bool)>> {
    let rooms = g.voice_channels().filter(|r| has_friends(state, r) && !joined(state, g.id, r.id));
    rooms.map(|room| {
        let mut all: Vec<_> = room.members_in_voice.iter().map(|m| account_to_steam_id(*m)).map(|id| (state.persona(id), state.friends.get(&id) == Some(&Relationship::Friend))).collect();
        all.sort_by_key(|(_, friend)| !friend);
        all
    }).collect()
}

/// Paints them in a row 22 points high from `at` on, each channel in a box.
pub(super) fn paint_faces(ui: &Ui, at: egui::Pos2, right: f32, rooms: &[Vec<(Persona, bool)>]) {
    glyphs::paint(ui, Rect::from_min_size(at, Vec2::splat(20.0)), glyphs::VOICE, hex(0x5e6d64));
    let mut x = at.x + 24.0;
    for room in rooms {
        // Friends overlap a little, the others are small and pale.
        let sizes: Vec<f32> = room.iter().map(|(_, friend)| if *friend { 20.0 } else { 16.0 }).collect();
        let wide = sizes.iter().sum::<f32>() + 2.0;
        if x + wide > right {
            // shortcut: Steam goes on in another row. A list that wide is rare.
            break;
        }
        let place = Rect::from_min_size(pos2(x, at.y), vec2(wide, 22.0));
        ui.painter().rect(place, 3, hex(0x3c4e58), Stroke::new(1.0, hex(0x64705b)), StrokeKind::Inside);
        let mut left = x + 1.0;
        for ((p, friend), size) in room.iter().zip(&sizes) {
            let rect = Rect::from_center_size(pos2(left + size / 2.0, place.center().y), Vec2::splat(*size));
            if !w::paint_cover(ui, rect, &art::avatar(p.avatar_hash.as_deref()), SQUARE) {
                ui.painter().rect_filled(rect, SQUARE, s::MENU);
            }
            if !friend {
                ui.painter().rect_filled(rect, SQUARE, hex(0x3c4e58).gamma_multiply(0.5));
            }
            left += size;
        }
        x += wide + 4.0;
    }
}

/// The bar of the friends list.
pub(super) fn list_bar(ui: &mut Ui, cx: &mut Cx, rect: Rect) {
    let Some(call) = &cx.state.voice.call else {
        ui.painter().rect_filled(rect, SQUARE, hex(0x1c232c));
        return;
    };
    if bar(ui, rect, cx.state, cx.client, call) {
        cx.asked.push(Ask::Chat(chat_of(call)));
    }
}

// ---------- in the menu of a person ----------

/// The volume of somebody in a call with me, from nothing to twice as loud, and
/// what turns it off.
pub(super) fn volume(ui: &mut Ui, state: &Client, client: &impl Sender, who: SteamId) {
    // The menu is as wide as its entries, and this fills it.
    let wide = if ui.is_sizing_pass() { 200.0 } else { ui.available_width().max(200.0) };
    let (row, _) = ui.allocate_exact_size(vec2(wide, 26.0), Sense::hover());
    // What was chosen here counts until the client has another volume than then.
    let chosen = Id::unique(("voice-volume-chosen", who));
    let known = state.voice_settings.volume_of(who);
    let now = ui.data(|d| d.get_temp::<(f32, f32)>(chosen)).filter(|(then, _)| *then == known).map_or(known, |(_, volume)| volume);
    let send = |volume: f32| {
        ui.data_mut(|d| d.insert_temp(chosen, (known, volume)));
        client.send(Command::Voice(VoiceOp::SetPersonVolume(who, volume)));
    };
    // Off is a volume of nothing. The one before is kept here for the way back.
    let id = Id::unique(("voice-volume-before", who));
    let before = ui.data(|d| d.get_temp::<f32>(id)).filter(|_| now == 0.0);
    let mut shown = before.unwrap_or(now);

    let mute = Rect::from_center_size(pos2(row.left() + 14.0, row.center().y), Vec2::splat(20.0));
    let resp = spot(ui, "voice-volume-off", mute, if now == 0.0 { t!("Unmute") } else { t!("Mute") });
    let color = w::mix(hex(0xdcdcdc).gamma_multiply(0.8), Color32::WHITE, over(ui, &resp));
    glyphs::paint(ui, mute, glyphs::SPEAKER, if now == 0.0 { color.gamma_multiply(0.5) } else { color });
    if now == 0.0 {
        ui.painter().line_segment([mute.left_bottom() + vec2(3.0, -3.0), mute.right_top() + vec2(-3.0, 3.0)], Stroke::new(1.6, Color32::WHITE));
    }
    s::focus(ui, &resp, mute, 2);
    if hand(resp).clicked() {
        if now > 0.0 {
            ui.data_mut(|d| d.insert_temp(id, now));
            send(0.0);
        } else {
            send(before.unwrap_or(1.0));
        }
    }

    let bar = Rect::from_min_max(pos2(mute.right() + 10.0, row.center().y - 9.0), pos2(row.right() - 40.0, row.center().y + 9.0));
    let resp = ui.interact(bar, ui.scope_id().with("voice-volume"), Sense::click_and_drag());
    let pulled = resp.interact_pointer_pos().filter(|_| resp.is_pointer_button_down_on() || resp.clicked()).map(|at| egui::remap_clamp(at.x, bar.x_range(), 0.0..=2.0));
    let mut keys = 0.0;
    if resp.has_focus() {
        let filter = egui::EventFilter { horizontal_arrows: true, ..Default::default() };
        ui.memory_mut(|m| m.set_focus_lock_filter(resp.id, filter));
        keys = ui.input(|i| i.num_presses(egui::Key::ArrowRight) as f32 - i.num_presses(egui::Key::ArrowLeft) as f32);
    }
    // Steps of two hundredths, as on Steam's slider with its hundred steps.
    let step = |volume: f32| ((volume * 50.0).round() / 50.0).clamp(0.0, 2.0);
    if let Some(new) = pulled.or((keys != 0.0).then_some(shown + 0.02 * keys)).map(step).filter(|new| *new != shown) {
        shown = new;
        ui.data_mut(|d| d.remove::<f32>(id));
        send(new);
    }
    resp.widget_info(|| WidgetInfo::slider(true, shown as f64 * 100.0, t!("Volume")));
    let track = Rect::from_center_size(bar.center(), vec2(bar.width(), 10.0));
    let p = ui.painter();
    p.rect(track, 5, hex(0x202226), Stroke::new(4.0, hex(0x2a2d33)), StrokeKind::Inside);
    let x = egui::remap_clamp(shown, 0.0..=2.0, bar.x_range().shrink(6.0));
    let (value, grip) = if now == 0.0 { ([hex(0x555658), hex(0x434447)], hex(0x4c4d50)) } else { ([hex(0x00ccff), hex(0x2d73ff)], w::mix(hex(0x89e7ff), hex(0x80aaff), 0.5)) };
    w::gradient_rounded(p, track.shrink(3.0).with_max_x(x.max(track.left() + 3.0)), value[0], value[1], false, CornerRadius::same(2));
    p.circle_filled(pos2(x, bar.center().y), 6.0, grip);
    s::focus(ui, &resp, bar, 4);
    hand(resp);
    s::line(ui.painter(), pos2(row.right() - 18.0, row.center().y), Align::Center, &format!("{}%", (shown * 100.0).round()), w::font(10.0), hex(0x9ca4a7));
}

/// The entries about a voice chat with somebody. `here`: from their own chat,
/// which has a button for it.
pub(super) fn entries(rows: &mut menu::Rows, cx: &mut Cx, p: &Persona, here: bool) {
    let id = p.steam_id;
    if with_friend(cx.state, id).is_some() {
        if rows.item(t!("Stop Voice Chat")) {
            cx.client.send(Command::Voice(VoiceOp::Leave));
        }
        return;
    }
    if here || unreachable(cx.state, p).is_some() {
        return;
    }
    // While I am in a channel, others are asked into it.
    if let Some(CallTarget::Room { group, room }) = cx.state.voice.call.as_ref().map(|c| c.target) {
        let member = cx.state.chat_groups.get(&group).is_some_and(|g| g.members.iter().any(|m| m.steam_id == id));
        if !member && rows.item(t!("Invite to Voice Channel")) {
            cx.asked.push(Ask::Dialog(super::friends_dialogs::Dialog::Invite { friend: id, group, room: Some(room) }));
        }
        return;
    }
    let way = web::way(cx.state);
    if rows.explained(t!("Start Voice Chat"), web::help(&way).as_deref().unwrap_or_default(), way != web::Way::None) {
        if way == web::Way::Call {
            cx.asked.push(Ask::Chat(ChatTarget::Friend(id)));
        }
        web::begin(&rows.place(|ui| ui.ctx().clone()), cx.state, cx.client, VoiceOp::CallFriend(id));
    }
}

// ---------- calls that come, and questions ----------

/// What goes on while calls come and end. Called on every frame, see
/// [`super::windows`].
pub fn follow(app: &mut SteamApp, ctx: &egui::Context) {
    if app.state.voice.call.is_none() {
        ctx.data_mut(|d| d.remove::<f64>(since()));
    }
    let steam = ui::steam(&app.prefs.theme);
    // The other themes have a button for each voice channel, but nothing to take
    // a friend's call or to end one. So there none rings, and none goes on.
    let quiet = app.do_not_disturb() || !steam;
    if !steam && app.state.voice.call.as_ref().is_some_and(|c| matches!(c.target, CallTarget::Friend(_))) {
        app.client.send(Command::Voice(VoiceOp::Leave));
    }
    if app.state.voice_ready && app.steam.voice.told != Some(quiet) {
        app.steam.voice.told = Some(quiet);
        app.client.send(Command::Voice(VoiceOp::DoNotDisturb(quiet)));
    }
}

/// The chat `closed` is gone from the window with the chats. If its call goes
/// on, the player hears of it in the window `window`.
pub(super) fn closed(app: &mut SteamApp, closed: &[ChatTarget], window: ViewportId) {
    let on = app.state.voice.call.as_ref().map(chat_of);
    if !app.prefs.steam_friends.voice_goes_on && on.is_some_and(|on| closed.contains(&on)) {
        app.steam.voice.question = Some((window, Question::StillOn { again: true }));
    }
}

/// Aurora has left a call in which nobody else was for an hour.
pub fn left(app: &mut SteamApp, now: f64) {
    if ui::steam(&app.prefs.theme) {
        app.steam.voice.question = Some((ViewportId::ROOT, Question::Left));
    } else {
        app.toast(now, t!("Voice Chat Timed Out"), alone());
    }
}

fn alone() -> &'static str {
    t!("You were alone in the voice chat for an hour and nothing was said, so Aurora has left it.")
}

/// The open question, over the window it belongs to.
pub fn questions(app: &mut SteamApp, ctx: &egui::Context) {
    let Some((window, mut question)) = app.steam.voice.question else { return };
    if window != ctx.viewport_id() {
        return;
    }
    let still = matches!(question, Question::StillOn { .. });
    // Nobody has to be told of a call that has ended meanwhile.
    let call = app.state.voice.call.as_ref();
    let mut open = !still || call.is_some();
    if open {
        let modal = w::modal(ctx, Id::unique("steam-voice-question")).show(ctx, |ui| {
            ui.set_width(s::dialog_width(ctx, 420.0));
            ui.spacing_mut().item_spacing.y = 8.0;
            contents(ui, &app.state, &app.client, &mut question)
        });
        open = !modal.should_close() && !modal.inner;
    }
    app.steam.voice.question = open.then_some((window, question));
    if !open && question == (Question::StillOn { again: false }) {
        app.prefs.steam_friends.voice_goes_on = true;
    }
}

/// True when it is to be closed.
fn contents(ui: &mut Ui, state: &Client, client: &impl Sender, question: &mut Question) -> bool {
    match question {
        Question::Left => {
            s::dialog_title(ui, t!("Voice Chat Timed Out"), false);
            s::dialog_text(ui, alone());
            s::dialog_choice(ui, &[(t!("OK"), s::Look::Blue, true)], Some(0)).is_some()
        }
        Question::StillOn { again } => {
            s::dialog_title(ui, t!("Voice Still Active"), false);
            s::dialog_text(ui, t!("Closing the chat does not end the call. The button at the right leaves it, here and in the friends list."));
            if let Some(call) = &state.voice.call {
                let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 44.0), Sense::hover());
                bar(ui, rect, state, client, call);
                ui.painter().circle_stroke(pos2(rect.right() - 24.0, rect.center().y), 21.0, Stroke::new(2.0, hex(0xe22a27)));
            }
            let mut never = !*again;
            s::check(ui, &mut never, t!("Hide this message from now on"));
            *again = !never;
            s::dialog_choice(ui, &[(t!("Continue|voice"), s::Look::Blue, true)], Some(0)).is_some()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::friends::bench::{Bench, friend, place};
    use egui::PointerButton::{Primary, Secondary};
    use egui::Pos2;
    use model::voice::{TalkKey, VoiceState};
    use std::cell::RefCell;

    const ME: SteamId = account_to_steam_id(1);
    const WREN: SteamId = account_to_steam_id(2);
    const NOVA: SteamId = account_to_steam_id(3);

    struct Into<'a>(&'a RefCell<Vec<Command>>);

    impl Sender for Into<'_> {
        fn send(&self, cmd: Command) {
            self.0.borrow_mut().push(cmd);
        }
    }

    /// Something of this file on a window, with what it asks of the client.
    struct Stage {
        egui: egui::Context,
        state: Client,
        sent: RefCell<Vec<Command>>,
        time: f64,
    }

    type Texts = Vec<(String, Rect)>;

    impl Stage {
        fn new() -> Self {
            let egui = egui::Context::default();
            egui_extras::install_image_loaders(&egui);
            ui::install_fonts(&egui);
            ui::Theme { widget_style: ui::WidgetStyle::Steam, ..ui::Theme::nevko() }.apply(&egui);
            let mut state = Client { steam_id: ME, voice_ready: true, ..Default::default() };
            for (id, name) in [(ME, "Me"), (WREN, "Wren"), (NOVA, "Nova")] {
                state.personas.insert(id, friend(id, name, PersonaState::Online, None));
            }
            state.friends.insert(WREN, Relationship::Friend);
            Self { egui, state, sent: RefCell::default(), time: 0.0 }
        }

        fn call(&mut self, target: CallTarget, phase: CallPhase, people: &[SteamId]) -> &mut Call {
            let people = people.iter().map(|id| Participant { steam_id: *id, ..Default::default() }).collect();
            let call = Call { target, phase, people, muted: false, deaf: false, mic_problem: None, speaker_problem: None, mine: true, agreed: phase == CallPhase::InCall, again: false, left: false };
            self.state.voice = VoiceState { call: Some(call), ..Default::default() };
            self.state.voice.call.as_mut().unwrap()
        }

        fn frame<R>(&mut self, events: Vec<Event>, add: impl FnMut(&mut Ui, &Client, &Into) -> R) -> (Texts, R) {
            let (shapes, got) = self.shapes(events, add);
            (super::super::settings_window::texts(&shapes), got)
        }

        fn shapes<R>(&mut self, events: Vec<Event>, mut add: impl FnMut(&mut Ui, &Client, &Into) -> R) -> (Vec<egui::epaint::ClippedShape>, R) {
            self.time += 0.2;
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(740.0, 600.0))), time: Some(self.time), events, ..Default::default() };
            let mut got = None;
            let mut out = self.egui.clone().run_ui(input, |ui| {
                ui.spacing_mut().item_spacing = Vec2::ZERO;
                got = Some(add(ui, &self.state, &Into(&self.sent)));
            });
            out.textures_delta.clear();
            (out.shapes, got.unwrap())
        }

        /// What is there once nothing moves any more.
        fn texts<R>(&mut self, mut add: impl FnMut(&mut Ui, &Client, &Into) -> R) -> Texts {
            (0..6).map(|_| self.frame(vec![], &mut add).0).last().unwrap()
        }

        /// What a click at `at` asks for.
        fn click<R>(&mut self, at: Pos2, mut add: impl FnMut(&mut Ui, &Client, &Into) -> R) -> Vec<VoiceOp> {
            self.texts(&mut add);
            let press = |pressed| Event::PointerButton { pos: at, button: Primary, pressed, modifiers: Default::default() };
            for events in [vec![Event::PointerMoved(at)], vec![press(true)], vec![press(false)], vec![], vec![Event::PointerGone]] {
                self.frame(events, &mut add);
            }
            self.sent.take().into_iter().map(|c| if let Command::Voice(op) = c { op } else { panic!("{c:?}") }).collect()
        }
    }

    fn beside(to: ChatRecipient) -> impl FnMut(&mut Ui, &Client, &Into) {
        move |ui, state, client| {
            let id = Id::unique("test-field");
            let wide = beside_field(ui, id, state, &to);
            toggle(ui, id, Rect::from_min_size(pos2(100.0, 100.0), vec2(wide, 50.0)), state, client, &to);
        }
    }

    /// The middle of the button for the voice chat, of the microphone and of the sound.
    const PLACES: [Pos2; 3] = [pos2(125.0, 125.0), pos2(171.0, 125.0), pos2(217.0, 125.0)];

    #[test]
    fn the_button_beside_the_field_calls_and_hangs_up() {
        let mut b = Stage::new();
        let wren = || beside(ChatRecipient::Friend(WREN));
        assert_eq!(b.click(PLACES[1], wren()), [], "there is nothing without a call");
        assert_eq!(b.click(PLACES[0], wren()), [VoiceOp::CallFriend(WREN)]);
        b.call(CallTarget::Friend(WREN), CallPhase::Connecting, &[]);
        assert_eq!(b.click(PLACES[0], wren()), [VoiceOp::Leave], "also before anybody has picked up");
        // The chat with somebody else has nothing to do with that call.
        b.state.friends.insert(NOVA, Relationship::Friend);
        assert_eq!(b.click(PLACES[0], beside(ChatRecipient::Friend(NOVA))), [VoiceOp::CallFriend(NOVA)]);
        // Strangers and people who are not there can't be called.
        b.state.voice.call = None;
        b.state.friends.remove(&NOVA);
        b.state.personas.get_mut(&WREN).unwrap().state = PersonaState::Offline;
        assert_eq!(b.click(PLACES[0], wren()), []);
        assert_eq!(b.click(PLACES[0], beside(ChatRecipient::Friend(NOVA))), []);
        assert_eq!(unreachable(&b.state, &b.state.persona(NOVA)).unwrap(), "No voice chat: Nova is not one of your friends.");
        assert_eq!(unreachable(&b.state, &b.state.persona(WREN)).unwrap(), "No voice chat: Wren is offline at the moment.");
    }

    #[test]
    fn who_hears_nobody_is_not_heard_either() {
        let mut b = Stage::new();
        let wren = || beside(ChatRecipient::Friend(WREN));
        use VoiceOp::{SetDeaf, SetMuted};
        for (muted, deaf, microphone, sound) in [
            (false, false, vec![SetMuted(true)], vec![SetMuted(true), SetDeaf(true)]),
            (true, false, vec![SetMuted(false)], vec![SetDeaf(true)]),
            (true, true, vec![SetDeaf(false), SetMuted(false)], vec![SetMuted(false), SetDeaf(false)]),
        ] {
            let call = b.call(CallTarget::Friend(WREN), CallPhase::InCall, &[ME, WREN]);
            (call.muted, call.deaf) = (muted, deaf);
            assert_eq!((b.click(PLACES[1], wren()), b.click(PLACES[2], wren())), (microphone, sound), "{muted} {deaf}");
        }
        // With a key its name stands under them.
        b.state.voice_settings.mode = TalkMode::PushToTalk;
        assert!(b.texts(wren()).is_empty(), "no key was chosen");
        b.state.voice_settings.key = Some(TalkKey { name: "F9".into(), label: "F9".into() });
        assert!((place(&b.texts(wren()), "F9").center().x - (100.0 + 49.0 + 43.5)).abs() < 1.0);
    }

    fn press(at: Pos2, pressed: bool) -> Vec<Event> {
        vec![Event::PointerButton { pos: at, button: Primary, pressed, modifiers: Default::default() }]
    }

    fn enter(pressed: bool) -> Vec<Event> {
        vec![Event::Key { key: Key::Enter, physical_key: None, pressed, repeat: false, modifiers: Default::default() }]
    }

    #[test]
    fn a_held_key_counts_once() {
        let mut b = Stage::new();
        let wren = || beside(ChatRecipient::Friend(WREN));
        b.frame(vec![Event::PointerMoved(PLACES[0])], wren());
        b.frame(vec![], wren());
        let button = b.egui.interaction_snapshot(|s| s.hovered.iter().copied().next()).unwrap();
        b.egui.memory_mut(|m| m.request_focus(button));
        let sent = |b: &Stage| b.sent.take().iter().map(|c| format!("{c:?}")).collect::<Vec<_>>();
        b.frame(enter(true), wren());
        assert_eq!(sent(&b), [format!("Voice(CallFriend({WREN}))")]);
        b.call(CallTarget::Friend(WREN), CallPhase::Connecting, &[]);
        // The desktop goes on with it, for seconds.
        (0..12).for_each(|_| _ = b.frame(enter(true), wren()));
        assert_eq!(sent(&b), Vec::<String>::new());
        b.frame(enter(false), wren());
        b.frame(enter(true), wren());
        assert_eq!(sent(&b), ["Voice(Leave)"]);
    }

    fn group(rooms: &[(u64, &str, &[SteamId])]) -> ChatGroup {
        let room = |(id, name, there): &(u64, &str, &[SteamId])| ChatRoomChannel { id: *id, name: (*name).into(), voice_allowed: true, members_in_voice: there.iter().map(|p| steam_id_to_account(*p)).collect(), ..Default::default() };
        ChatGroup { id: 7, name: "Squad".into(), rooms: rooms.iter().map(room).collect(), my_rank: 50, ..Default::default() }
    }

    #[test]
    fn in_a_group_the_button_goes_into_a_channel() {
        let mut b = Stage::new();
        let to = || beside(ChatRecipient::Group { group_id: 7, chat_id: 1 });
        b.state.chat_groups.insert(7, group(&[]));
        assert_eq!(b.click(PLACES[0], to()), [VoiceOp::NewRoom { group: 7 }]);
        for events in [press(PLACES[0], true), press(PLACES[0], false)] {
            b.frame(events, to());
        }
        assert!(b.sent.borrow().is_empty(), "a double click makes one channel");
        b.state.chat_groups.insert(7, group(&[(3, "Lobby", &[])]));
        assert_eq!(b.click(PLACES[0], to()), [VoiceOp::JoinRoom { group: 7, room: 3 }]);
        // With several there is a list to choose from.
        b.state.chat_groups.insert(7, group(&[(3, "Lobby", &[]), (4, "Raid", &[]), (5, "", &[])]));
        assert_eq!(b.click(PLACES[0], to()), []);
        let list = b.texts(to());
        place(&list, "Voice Channel");
        let raid = place(&list, "Raid").center();
        let press = |pressed| vec![Event::PointerButton { pos: raid, button: Primary, pressed, modifiers: Default::default() }];
        for events in [vec![Event::PointerMoved(raid)], press(true), press(false)] {
            b.frame(events, to());
        }
        assert!(matches!(b.sent.take()[..], [Command::Voice(VoiceOp::JoinRoom { group: 7, room: 4 })]));
        b.call(CallTarget::Room { group: 7, room: 4 }, CallPhase::InCall, &[ME]);
        assert_eq!(b.click(PLACES[0], to()), [VoiceOp::Leave]);
    }

    fn over_the_chat(ui: &mut Ui, state: &Client, client: &Into) -> Option<Action> {
        friend_bar(ui, Rect::from_min_size(Pos2::ZERO, vec2(740.0, OVER_CHAT)), state, client, WREN, 1.0).1
    }

    #[test]
    fn a_call_that_comes_can_be_taken_or_not() {
        let mut b = Stage::new();
        b.state.voice.incoming = vec![WREN];
        let texts = b.texts(over_the_chat);
        place(&texts, "Wren wants to talk with you by voice");
        assert!((place(&texts, "Start Talking").left() - (46.0 + 16.0)).abs() < 1.0);
        let at = |text: &str| place(&texts, text).center();
        assert_eq!(b.click(at("Start Talking"), over_the_chat), [VoiceOp::Accept(WREN)]);
        assert_eq!(b.click(at("Decline"), over_the_chat), [VoiceOp::Decline(WREN)]);
        assert_eq!(b.click(pos2(740.0 - 32.0, 20.0), over_the_chat), [VoiceOp::Decline(WREN)], "the cross");
        // The caller stands first. My place is still empty, and a click on it takes the call.
        let first = place(&texts, "Decline").right() + 16.0 + 8.0;
        assert_eq!(b.click(pos2(first + 18.0, 20.0), over_the_chat), []);
        assert_eq!(b.click(pos2(first + 44.0 + 18.0, 20.0), over_the_chat), [VoiceOp::Accept(WREN)]);
        // Without room for the pictures the cross stands alone.
        let within = |wide: f32| move |ui: &mut Ui, state: &Client, client: &Into| friend_bar(ui, Rect::from_min_size(Pos2::ZERO, vec2(wide, OVER_CHAT)), state, client, WREN, 1.0).0.is_some();
        let needed = first + 36.0 + 56.0;
        assert_eq!([needed + 1.0, needed - 1.0].map(|wide| b.frame(vec![], within(wide)).1), [true, false]);
        assert!(!b.texts(within(needed - 1.0)).iter().any(|t| t.0.contains('…')));
        assert_eq!(b.click(pos2(needed - 1.0 - 32.0, 20.0), within(needed - 1.0)), [VoiceOp::Decline(WREN)]);
        // Who calls waits like a message, in the tab too.
        assert!(calls(&b.state, WREN) && !calls(&b.state, NOVA));
    }

    #[test]
    fn the_buttons_of_the_bar_light_up() {
        let mut b = Stage::new();
        b.state.voice.incoming = vec![WREN];
        let texts = b.texts(over_the_chat);
        let mut has = |at: Pos2, colors: [u32; 3]| {
            (0..3).for_each(|_| _ = b.frame(vec![Event::PointerMoved(at)], over_the_chat));
            let shapes = b.shapes(vec![], over_the_chat).0;
            let all: Vec<Color32> = shapes.iter().flat_map(|s| match &s.shape {
                egui::Shape::Mesh(m) => m.vertices.iter().map(|v| v.color).collect(),
                egui::Shape::Circle(c) => vec![c.fill],
                _ => vec![],
            }).collect();
            colors.map(|c| all.contains(&hex(c)))
        };
        // The green one, the red one and the disc of the cross.
        let [green, red] = ["Start Talking", "Decline"].map(|text| place(&texts, text).center());
        let (rest, lit) = ([0x10ce4f, 0xd92b00, 0x222222], [0x16f72d, 0xed3500, 0x555555]);
        assert_eq!((has(pos2(400.0, 300.0), rest), has(pos2(400.0, 300.0), lit)), ([true; 3], [false; 3]));
        assert_eq!(has(green, lit), [true, false, false]);
        assert_eq!(has(red, lit), [false, true, false]);
        assert_eq!(has(pos2(740.0 - 32.0, 20.0), lit), [false, false, true]);
    }

    #[test]
    fn the_bar_tells_how_far_a_call_is() {
        let mut b = Stage::new();
        let wren = CallTarget::Friend(WREN);
        let has = |b: &mut Stage, words: &[&str]| {
            let texts = b.texts(over_the_chat);
            words.iter().for_each(|w| _ = place(&texts, w));
            assert_eq!(texts.len(), words.len(), "{texts:?}");
        };
        b.call(wren, CallPhase::Ringing, &[]);
        has(&mut b, &["End Voice Chat", "Waiting for Wren to join"]);
        assert_eq!(b.click(pos2(740.0 - 32.0, 20.0), over_the_chat), [VoiceOp::Leave]);
        // Only a connection that takes long is worth a word.
        let c = b.call(wren, CallPhase::Connecting, &[]);
        (c.agreed, c.mine) = (true, false);
        let words = |b: &mut Stage| b.frame(vec![], over_the_chat).0.into_iter().map(|t| t.0).collect::<Vec<_>>();
        assert_eq!(words(&mut b), ["Stop Talking", ""]);
        b.time += PATIENCE;
        assert_eq!(words(&mut b), ["Stop Talking", "Connecting…"]);
        b.state.voice.call.as_mut().unwrap().again = true;
        assert_eq!(words(&mut b), ["Stop Talking", "Reconnecting…"]);
        b.call(wren, CallPhase::InCall, &[ME]);
        has(&mut b, &["Stop Talking", "Waiting on Wren to connect…"]);
        b.call(wren, CallPhase::InCall, &[ME, WREN]);
        has(&mut b, &["Stop Talking", "Voice chatting with Wren"]);
        assert_eq!(b.click(pos2(740.0 - 32.0, 20.0), over_the_chat), [], "no cross any more");
        b.call(wren, CallPhase::InCall, &[ME]).left = true;
        has(&mut b, &["End Voice Chat", "Waiting for Wren to join"]);
        // The cog leads to the settings.
        b.frame(vec![Event::PointerMoved(pos2(23.0, 20.0))], over_the_chat);
        let press = |pressed| vec![Event::PointerButton { pos: pos2(23.0, 20.0), button: Primary, pressed, modifiers: Default::default() }];
        b.frame(press(true), over_the_chat);
        assert!(matches!(b.frame(press(false), over_the_chat).1, Some(Action::Navigate { page, arg: Some(arg) }) if page == "settings" && arg == "voice"));
    }

    /// The channels of the group 7 one under the other, 200 wide.
    fn column(modal: &RefCell<GroupUiState>) -> impl FnMut(&mut Ui, &Client, &Into) + '_ {
        |ui, state, client| {
            ui.set_max_width(200.0);
            let g = &state.chat_groups[&7];
            for room in &g.rooms {
                let before = ui.cursor().top();
                let people = channel(ui, state, client, g, room, &mut modal.borrow_mut(), false);
                assert_eq!(ui.cursor().top() - before, channel_high(state, g, room, false));
                assert_eq!(people.len(), people_in(state, g, room).len());
            }
        }
    }

    #[test]
    fn a_click_on_a_channel_goes_into_it() {
        let mut b = Stage::new();
        let modal = RefCell::new(GroupUiState::default());
        b.state.chat_groups.insert(7, group(&[(3, "Lobby", &[WREN, NOVA]), (4, "Raid", &[])]));
        let texts = b.texts(column(&modal));
        assert!((place(&texts, "Lobby").left() - (2.0 + 34.0)).abs() <= 1.0);
        assert_eq!(place(&texts, "Nova").center().y - place(&texts, "Wren").center().y, 32.0);
        let join = |room| [VoiceOp::JoinRoom { group: 7, room }];
        for (text, room) in [("Lobby", 3), ("Raid", 4), ("Nova", 3)] {
            assert_eq!(b.click(place(&texts, text).center(), column(&modal)), join(room), "{text}");
        }
        // In it another click does nothing. The door is at the lower right.
        b.call(CallTarget::Room { group: 7, room: 3 }, CallPhase::InCall, &[WREN, NOVA, ME]).people[1].loud = 60;
        let texts = b.texts(column(&modal));
        assert_eq!(b.click(place(&texts, "Lobby").center(), column(&modal)), []);
        let bottom = 10.0 + 26.0 + 3.0 * 32.0 + 6.0 + 32.0;
        assert_eq!(b.click(pos2(200.0 - 15.0, bottom - 14.0), column(&modal)), [VoiceOp::Leave]);
        assert!(place(&texts, "Me").top() > place(&texts, "Nova").bottom(), "I am the last one");
        assert_eq!(b.click(place(&texts, "Raid").center(), column(&modal)), join(4));
        // Nobody else is there.
        b.state.chat_groups.insert(7, group(&[(3, "", &[])]));
        let texts = b.texts(column(&modal));
        place(&texts, "Voice Channel");
        place(&texts, "You are alone in this voice channel");
        assert!(modal.borrow().modal.is_none());
    }

    #[test]
    fn a_double_click_on_the_door_joins_no_other_channel() {
        let mut b = Stage::new();
        let modal = RefCell::new(GroupUiState::default());
        let mut settled = |ui: &mut Ui, state: &Client, client: &Into| {
            column(&modal)(ui, state, client);
            settle(ui, state, ui.max_rect());
        };
        let rooms: [(u64, &str, &[SteamId]); 5] = [(3, "", &[]), (4, "Raid", &[]), (5, "Lobby", &[]), (6, "Talk", &[]), (8, "Quiet", &[])];
        b.state.chat_groups.insert(7, group(&rooms));
        b.call(CallTarget::Room { group: 7, room: 3 }, CallPhase::InCall, &[ME]);
        // I am alone: a line for me and one that says so.
        let door = pos2(200.0 - 15.0, 10.0 + 26.0 + 32.0 + 6.0 + 24.0 + 18.0);
        assert_eq!(b.click(door, &mut settled), [VoiceOp::Leave]);
        // Without a name it goes with the last one, and the others move up.
        b.state.voice = VoiceState::default();
        b.state.chat_groups.insert(7, group(&rooms[1..]));
        b.frame(vec![Event::PointerMoved(door)], &mut settled);
        for events in [press(door, true), press(door, false)] {
            b.frame(events, &mut settled);
        }
        assert!(b.sent.borrow().is_empty());
        assert_eq!(b.click(door, &mut settled), [VoiceOp::JoinRoom { group: 7, room: 8 }], "another channel is there");
    }

    /// The window with the friends, with all channels of a group under it.
    fn unfolded(rooms: &[(u64, &str, &[SteamId])]) -> Bench {
        let mut b = Bench::new(&[friend(WREN, "Wren", PersonaState::Online, None)]);
        b.state.chat_groups.insert(7, group(rooms));
        b.saved.chats_high = 400.0;
        b.view.unfolded.insert(7);
        (0..14).for_each(|_| _ = b.frame(vec![]));
        b
    }

    #[test]
    fn in_the_friends_list_the_channels_lie_on_a_band() {
        let mut b = unfolded(&[(3, "Lobby", &[]), (4, "Raid", &[])]);
        let (texts, rects) = b.frame(vec![]);
        let bands: Vec<Rect> = rects.iter().filter(|r| r.1 == Color32::from_black_alpha(0x22)).map(|r| r.0).collect();
        let [band] = bands[..] else { panic!("{bands:?}") };
        let (lobby, raid) = (place(&texts, "Lobby"), place(&texts, "Raid"));
        // As wide as the rows of the list.
        assert_eq!((band.left(), band.width(), band.height()), (0.0, 286.0, 4.0 + 2.0 * 35.0 + 5.0));
        assert!((lobby.center().y - (band.top() + 4.0 + 2.0 + 13.0)).abs() <= 1.0 && (raid.top() - lobby.top() - 35.0).abs() <= 1.0);
        // No box around a channel, and half of the light under the pointer.
        let channel = |rects: &[(Rect, Color32)]| rects.iter().filter(|r| (r.0.left(), r.0.width()) == (48.0, 194.0)).map(|r| r.1).collect::<Vec<_>>();
        assert_eq!(channel(&rects), []);
        b.frame(vec![Event::PointerMoved(raid.center())]);
        assert_eq!(channel(&b.frame(vec![]).1), [hex(0x17191d).gamma_multiply(0.5)]);
    }

    #[test]
    fn the_friends_list_follows_the_keyboard_to_a_channel() {
        let names: Vec<String> = (0..12).map(|n| format!("Channel {n}")).collect();
        let rooms: Vec<(u64, &str, &[SteamId])> = names.iter().enumerate().map(|(n, name)| (n as u64 + 3, name.as_str(), &[][..])).collect();
        let mut b = unfolded(&rooms);
        let mut seen = 0;
        for _ in 0..40 {
            for pressed in [true, false] {
                b.frame(vec![Event::Key { key: Key::Tab, physical_key: None, pressed, repeat: false, modifiers: Default::default() }]);
            }
            (0..20).for_each(|_| _ = b.frame(vec![]));
            let Some(resp) = b.egui.memory(|m| m.focused()).and_then(|id| b.egui.read_response(id)) else { continue };
            // A channel, by its size.
            if resp.rect.size() == vec2(194.0, 29.0) {
                seen += 1;
                assert_eq!(resp.interact_rect.size(), resp.rect.size(), "all of it is in sight: {:?}", resp.rect);
            }
        }
        assert!(seen >= 12, "{seen}");
    }

    #[test]
    fn the_channels_show_who_is_off_and_ask_before_one_is_deleted() {
        let mut b = Stage::new();
        let modal = RefCell::new(GroupUiState::default());
        let mut g = group(&[(3, "Lobby", &[WREN])]);
        g.role_actions = vec![model::ChatRoleActions { role_id: 1, ..model::ChatRoleActions::all() }];
        g.my_role_ids = vec![1];
        g.owner_id = ME;
        b.state.chat_groups.insert(7, g);
        let lobby = place(&b.texts(column(&modal)), "Lobby").center();
        let press = |pressed| vec![Event::PointerButton { pos: lobby, button: Secondary, pressed, modifiers: Default::default() }];
        for events in [vec![Event::PointerMoved(lobby)], press(true), press(false)] {
            b.frame(events, column(&modal));
        }
        let menu = b.texts(column(&modal));
        for text in ["Invite Friend to Voice", "Rename Channel", "Delete Channel"] {
            place(&menu, text);
        }
        assert_eq!(b.click(place(&menu, "Delete Channel").center(), column(&modal)), [], "nothing before the answer");
        assert!(matches!(modal.borrow().modal, Some(GroupModal::ConfirmDeleteChannel { group_id: 7, chat_id: 3 })));
    }

    #[test]
    fn the_friends_list_has_a_bar_while_a_call_is_on() {
        let mut b = Bench::new(&[friend(WREN, "Wren", PersonaState::Online, None)]);
        let still = |b: &mut Bench| (0..14).map(|_| b.frame(vec![]).0).last().unwrap();
        let friends = place(&still(&mut b), "FRIENDS").top();
        let mut stage = Stage::new();
        stage.call(CallTarget::Friend(WREN), CallPhase::InCall, &[ME, WREN]);
        b.state.voice = stage.state.voice.clone();
        let texts = still(&mut b);
        assert_eq!(place(&texts, "FRIENDS").top() - friends, 44.0);
        assert_eq!(place(&texts, "VOICE CHAT:").left(), 12.0);
        // Under one's own name there is a bar 44 high with three buttons at the right.
        let y = 75.0 + 22.0;
        for (x, ops) in [(300.0 - 24.0, "Leave"), (300.0 - 70.0, "SetMuted(true) SetDeaf(true)"), (300.0 - 116.0, "SetMuted(true)")] {
            b.sent();
            b.click(pos2(x, y), Primary);
            assert_eq!(b.sent().join(" "), ops.split(' ').map(|op| format!("Voice({op})")).collect::<Vec<_>>().join(" "));
        }
        // The name leads to the chat.
        b.click(place(&texts, "Wren").center(), Primary);
        assert_eq!(b.asked, [Ask::Chat(ChatTarget::Friend(WREN))]);
        (b.state.voice_settings.mode, b.state.voice_settings.key) = (TalkMode::PushToMute, Some(TalkKey { name: "F9".into(), label: "F9".into() }));
        let texts = still(&mut b);
        assert_eq!(place(&texts, "FRIENDS").top() - friends, 58.0);
        place(&texts, "Push F9 to mute");
    }

    #[test]
    fn the_menu_of_a_friend_begins_and_ends_a_call() {
        let mut b = Bench::new(&[friend(WREN, "Wren", PersonaState::Online, None), friend(NOVA, "Nova", PersonaState::Offline, None)]);
        b.size = vec2(700.0, 900.0);
        b.saved.folded.clear();
        let entry = |b: &mut Bench, who: &str, entry: &str| {
            // The bar of a call comes and goes.
            (0..12).for_each(|_| _ = b.frame(vec![]));
            // The bar has the name too, over the list.
            let at = b.frame(vec![]).0.iter().rfind(|t| t.0 == who).unwrap().1.center();
            let texts = b.click(at, Secondary);
            let found = texts.iter().find(|t| t.0 == entry).map(|t| t.1.center());
            if let Some(at) = found {
                b.click(at, Primary);
            } else {
                b.key(egui::Key::Escape);
            }
            b.sent().join(" ")
        };
        assert_eq!(entry(&mut b, "Wren", "Start Voice Chat"), format!("Voice(CallFriend({WREN}))"));
        assert_eq!(b.asked, [Ask::Chat(ChatTarget::Friend(WREN))], "their chat opens too");
        assert_eq!(entry(&mut b, "Nova", "Start Voice Chat"), "", "who is offline can't be called");
        let mut stage = Stage::new();
        stage.call(CallTarget::Friend(WREN), CallPhase::Ringing, &[]);
        b.state.voice = stage.state.voice.clone();
        assert_eq!(entry(&mut b, "Wren", "Stop Voice Chat"), "Voice(Leave)");
        // In a channel others are asked into it.
        stage.call(CallTarget::Room { group: 7, room: 3 }, CallPhase::InCall, &[ME]);
        b.state.voice = stage.state.voice.clone();
        b.state.chat_groups.insert(7, group(&[(3, "Lobby", &[])]));
        b.asked.clear();
        assert_eq!(entry(&mut b, "Wren", "Invite to Voice Channel"), "");
        assert_eq!(b.asked, [Ask::Dialog(super::super::friends_dialogs::Dialog::Invite { friend: WREN, group: 7, room: Some(3) })]);
    }

    #[test]
    fn a_long_note_does_not_stretch_the_menu() {
        let mut b = Bench::new(&[friend(WREN, "Wren", PersonaState::Online, None)]);
        b.size = vec2(700.0, 900.0);
        // No voice servers and no browser: the note says what is needed.
        b.state.voice_ready = false;
        (0..3).for_each(|_| _ = b.frame(vec![]));
        let wren = place(&b.frame(vec![]).0, "Wren").center();
        let texts = b.click(wren, Secondary);
        let note = texts.iter().find(|t| t.0.starts_with("Needs Chrome")).unwrap();
        assert!(note.1.width() <= 340.0 && note.1.height() > 20.0, "{note:?}");
    }

    #[test]
    fn everybody_has_a_volume_of_their_own() {
        let mut b = Stage::new();
        let bar = |ui: &mut Ui, state: &Client, client: &Into| {
            ui.set_max_width(200.0);
            volume(ui, state, client, WREN);
        };
        place(&b.texts(bar), "100%");
        // From 34 to 160: the middle is the usual volume, the end twice that.
        for (x, volume) in [(97.0, None), (34.0, Some(0.0)), (159.9, Some(2.0)), (65.5, Some(0.5))] {
            let sent = b.click(pos2(x, 13.0), bar);
            assert_eq!(sent, volume.map(|v| VoiceOp::SetPersonVolume(WREN, v)).into_iter().collect::<Vec<_>>(), "{x}");
            b.state.voice_settings.set_volume(WREN, volume.unwrap_or(1.0));
        }
        b.state.voice_settings.set_volume(WREN, 1.413);
        place(&b.texts(bar), "141%");
        assert!(b.sent.borrow().is_empty(), "looking at it changes nothing");
        b.state.voice_settings.set_volume(WREN, 1.4);
        place(&b.texts(bar), "140%");
        assert_eq!(b.click(pos2(14.0, 13.0), bar), [VoiceOp::SetPersonVolume(WREN, 0.0)]);
        b.state.voice_settings.set_volume(WREN, 0.0);
        place(&b.texts(bar), "140%");
        assert_eq!(b.click(pos2(14.0, 13.0), bar), [VoiceOp::SetPersonVolume(WREN, 1.4)], "back to what it was");
    }

    #[test]
    fn the_volume_does_not_stretch_the_menu() {
        let mut b = Stage::new();
        let menu = |ui: &mut Ui, state: &Client, client: &Into| {
            let resp = ui.interact(Rect::from_min_size(Pos2::ZERO, Vec2::splat(20.0)), Id::unique("somebody"), Sense::click());
            menu::plain(&resp, |rows| {
                rows.place(|ui| volume(ui, state, client, WREN));
                rows.item("View Profile");
            });
        };
        let at = pos2(10.0, 10.0);
        let press = |pressed| vec![Event::PointerButton { pos: at, button: Secondary, pressed, modifiers: Default::default() }];
        for events in [vec![Event::PointerMoved(at)], press(true), press(false)] {
            b.frame(events, menu);
        }
        let percent = place(&b.texts(menu), "100%");
        assert!((180.0..260.0).contains(&percent.right()), "{percent:?}");
    }

    #[test]
    fn the_chat_tells_of_calls_in_steams_words() {
        let b = Stage::new();
        let said = |line| told(&b.state, WREN, line);
        assert_eq!(said(CallLine::Calls), "Wren started a voice chat. Me has not joined yet.");
        assert_eq!(said(CallLine::Called), "Me started a voice chat. Wren has not joined yet.");
        assert_eq!((said(CallLine::EndedBy(WREN)), said(CallLine::EndedBy(ME))), ("Wren has ended voice chat.".into(), "Me has ended voice chat.".into()));
        assert_eq!(said(CallLine::Ended), "The voice chat has ended.");
    }

    #[test]
    fn friends_in_a_channel_show_under_the_group() {
        let mut b = Stage::new();
        let g = group(&[(3, "Lobby", &[NOVA, WREN]), (4, "Raid", &[NOVA]), (5, "Empty", &[])]);
        let faces = faces(&b.state, &g);
        assert_eq!(faces.iter().map(|room| room.iter().map(|(p, friend)| (p.steam_id, *friend)).collect::<Vec<_>>()).collect::<Vec<_>>(), [vec![(WREN, true), (NOVA, false)]], "only where a friend is");
        assert_eq!((under_group(&b.state, &g, false).count(), under_group(&b.state, &g, true).count()), (0, 3));
        b.call(CallTarget::Room { group: 7, room: 3 }, CallPhase::InCall, &[ME]);
        assert_eq!((under_group(&b.state, &g, false).map(|r| r.id).collect::<Vec<_>>(), super::faces(&b.state, &g).len()), (vec![3], 0), "my channel is there in full");
    }

    #[test]
    fn a_note_tells_that_the_call_goes_on() {
        let mut b = Stage::new();
        b.call(CallTarget::Friend(WREN), CallPhase::InCall, &[ME, WREN]);
        let question = RefCell::new(Question::StillOn { again: true });
        let dialog = |ui: &mut Ui, state: &Client, client: &Into| {
            ui.set_max_width(420.0);
            contents(ui, state, client, &mut question.borrow_mut())
        };
        let texts = b.texts(dialog);
        assert_eq!(b.click(place(&texts, "Hide this message from now on").center(), dialog), []);
        assert_eq!(*question.borrow(), Question::StillOn { again: false });
        // The same bar as in the friends list, with the door.
        assert_eq!(b.click(pos2(420.0 - 24.0, place(&texts, "Wren").center().y), dialog), [VoiceOp::Leave]);
    }
}
