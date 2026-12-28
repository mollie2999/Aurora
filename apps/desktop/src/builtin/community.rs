//! Community: friends, 1:1 chat, and group chats.

use super::chat_image_picker::ImagePicker;
use super::chat_outgoing as outgoing;
use super::friends_add::AddFriend;
use super::group_chat::{self, ChatTarget, GroupUiState};
use crate::steam::effects;
use crate::steam::picker::{self, Completion, Picked};
use ui::widgets::EditMenu;
use i18n::t;
use client::{ChatRecipient, Client, Command, Event, State};
use egui::{Align, Align2, CornerRadius, Key, Layout, Margin, Rect, Sense, Stroke, Ui, pos2, vec2};
use extensions::{Action, Ctx, Extension, Manifest, PageSpec};
use model::{GroupChatId, PersonaState, SteamId, art};
use std::collections::HashSet;
use ui::{Theme, icons, widgets as w};

#[derive(Default)]
pub struct Community {
    selected: Option<ChatTarget>,
    filter: String,
    input: String,
    loaded: HashSet<SteamId>,
    group_ui: GroupUiState,
    /// Friends page: which section, its search, the "add a friend" box.
    tab: FriendsTab,
    search: String,
    add: AddFriend,
    remove_confirm: Option<SteamId>,
    players_loaded: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum FriendsTab {
    #[default]
    Friends,
    Groups,
    Players,
    Add,
    Invites,
    Blocked,
}

impl Extension for Community {
    fn manifest(&self) -> Manifest {
        Manifest {
            id: "community",
            name: "Community",
            author: "Aurora",
            description: "Friends and chat",
            core: true,
            ..Manifest::DEFAULT
        }
    }

    fn pages(&self) -> Vec<PageSpec> {
        vec![PageSpec::new("community", "Friends", icons::USERS).hidden().order(35)]
    }

    fn on_navigate(&mut self, _page: &str, arg: Option<&str>) {
        if let Some(arg) = arg {
            if arg == "invites" {
                self.selected = None;
                self.tab = FriendsTab::Invites;
                return;
            }
            if arg == "friends" || arg == "add" {
                self.selected = None;
                self.tab = if arg == "add" { FriendsTab::Add } else { FriendsTab::Friends };
                return;
            }
            // Somebody's link: whose it is shows first, and it is used by a click.
            if let Some(link) = arg.strip_prefix("add:") {
                self.selected = None;
                self.tab = FriendsTab::Add;
                self.add.look_at(link);
                return;
            }
            if arg == "players" {
                self.selected = None;
                self.tab = FriendsTab::Players;
                self.players_loaded = false;
                return;
            }
            if let Some(rest) = arg.strip_prefix("group:") {
                let (gid_s, cid_s) = rest.split_once(':').unwrap_or((rest, ""));
                if let Ok(gid) = gid_s.parse::<GroupChatId>() {
                    self.selected = Some(ChatTarget::Group(gid));
                    self.group_ui.chat_id = cid_s.parse().ok();
                    return;
                }
            }
            if let Ok(id) = arg.parse::<SteamId>() {
                self.selected = Some(ChatTarget::Friend(id));
            }
        }
    }

    fn on_event(&mut self, event: &Event, ctx: &mut Ctx) {
        self.add.on_event(event);
        if let Event::FriendRequestRefused = event {
            ctx.toast(t!("The invitation was not sent. Try again."));
        }
        match event {
            Event::GroupJoined(gid) => {
                self.selected = Some(ChatTarget::Group(*gid));
                self.group_ui.chat_id = None;
            }
            Event::ChatGroupRemoved { group_id: gid, .. } if self.selected == Some(ChatTarget::Group(*gid)) => {
                self.selected = None;
            }
            _ => {}
        }
    }

    fn page(&mut self, _page: &str, ui: &mut Ui, ctx: &mut Ctx) {
        let t = ctx.theme.clone();
        if let Some(ChatTarget::Friend(id)) = self.selected {
            if self.loaded.insert(id) {
                ctx.send(Command::LoadHistory { friend: id });
            }
            if ctx.state.unread.contains_key(&id) {
                ctx.act(Action::MarkRead(id));
            }
        }

        let mut actions = Vec::new();
        let round = crate::chrome::panel_rounding(ui, themes::PanelSide::Left);
        egui::Panel::left("community-friends")
            .exact_size(300.0)
            .resizable(false)
            .frame(egui::Frame::new().fill(t.chrome).corner_radius(round).inner_margin(Margin { left: 16, right: 10, top: 18, bottom: 10 }))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    ui.label(w::text(icons::USERS, 20.0, t.text_dim));
                    ui.label(w::text_bold(t!("Friends"), 20.0, t.text));
                });
                ui.add_space(8.0);
                let width = ui.available_width() - 4.0;
                w::search(ui, &t, &mut self.filter, t!("Search friends & groups"), width);
                ui.add_space(8.0);
                let sel_group = match self.selected {
                    Some(ChatTarget::Group(gid)) => Some(gid),
                    _ => None,
                };
                let sender = client_of(ctx);
                if let Some(gid) = group_chat::group_list_section(ui, &t, ctx.state, &self.filter, sel_group, &mut self.group_ui, &sender, &mut actions) {
                    self.selected = Some(ChatTarget::Group(gid));
                    self.group_ui.chat_id = None;
                }
                ui.add_space(6.0);
                w::caption(ui, &t, &format!("{} · {}", t!("Friends"), ctx.state.friend_count()));
                let sel_friend = match self.selected {
                    Some(ChatTarget::Friend(id)) => Some(id),
                    _ => None,
                };
                if let Some(id) = friend_list(ui, &t, ctx.state, &self.filter, sel_friend) {
                    self.selected = Some(ChatTarget::Friend(id));
                }
            });

        let round = crate::chrome::panel_rounding(ui, themes::PanelSide::Center);
        egui::CentralPanel::default().frame(egui::Frame::new().fill(t.bg).corner_radius(round)).show(ui, |ui| match self.selected {
            Some(ChatTarget::Friend(id)) => self.conversation(ui, &t, ctx, id),
            Some(ChatTarget::Group(gid)) => self.group_conversation(ui, &t, ctx, gid, &mut actions),
            None => self.overview(ui, &t, ctx),
        });
        for a in actions {
            ctx.act(a);
        }
        group_chat::modals(ui.ctx(), &t, ctx.state, &client_of(ctx), &mut self.group_ui);
    }
}

impl Community {
    fn group_conversation(&mut self, ui: &mut Ui, t: &Theme, ctx: &mut Ctx, group_id: GroupChatId, actions: &mut Vec<Action>) {
        let Some(g) = ctx.state.chat_groups.get(&group_id).cloned() else {
            self.selected = None;
            return;
        };
        let name = ctx.state.group_display_name(&g);
        let sender = client_of(ctx);
        egui::Frame::new().fill(t.chrome).inner_margin(Margin::symmetric(24, 14)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                group_chat::group_avatar(ui, t, &g, &name, 44.0);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 1.0;
                    ui.add_space(3.0);
                    ui.label(w::text_bold(&name, 18.0, t.text));
                    let sub = if !g.tagline.is_empty() {
                        format!("{} · {}", g.tagline, t!("{n} members", n = g.active_member_count.max(g.members.len() as u32)))
                    } else {
                        t!("{n} members", n = g.active_member_count.max(g.members.len() as u32))
                    };
                    ui.label(w::text(sub, 13.0, t.text_dim));
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if w::icon_button(ui, t, icons::X, t!("Close conversation"), false, 0).clicked() {
                        self.selected = None;
                    }
                    group_chat::header_actions(ui, t, ctx.state, &sender, &g, &mut self.group_ui, false);
                });
            });
        });
        let rect = ui.max_rect();
        ui.painter().hline(rect.x_range(), ui.cursor().top(), Stroke::new(1.0, t.border));
        egui::Frame::new().inner_margin(Margin::symmetric(24, 12)).show(ui, |ui| {
            let h = ui.available_height();
            group_chat::group_view(ui, t, ctx.state, &sender, group_id, &mut self.group_ui, actions, false, h);
        });
    }

    fn conversation(&mut self, ui: &mut Ui, t: &Theme, ctx: &mut Ctx, id: SteamId) {
        let p = ctx.state.persona(id);
        egui::Frame::new().fill(t.chrome).inner_margin(Margin::symmetric(24, 14)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                w::avatar(ui, t, &art::avatar(p.avatar_hash.as_deref()), 44.0, Some(crate::shell::status_color(t, &p)));
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 1.0;
                    ui.add_space(3.0);
                    ui.label(w::text_bold(if p.name.is_empty() { id.to_string() } else { p.name.clone() }, 18.0, t.text));
                    let r = ui.add(egui::Label::new(w::text(crate::shell::status_text(ctx.state, &p), 13.0, crate::shell::status_color(t, &p))).sense(Sense::click()));
                    if let Some(game) = p.game_app_id.filter(|_| p.in_game()) {
                        if r.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                            ctx.act(crate::shell::game_page(ctx.state, game));
                        }
                    }
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    if w::icon_button(ui, t, icons::X, t!("Close conversation"), false, 0).clicked() {
                        self.selected = None;
                    }
                    if w::icon_button(ui, t, icons::COPY, t!("Copy SteamID"), false, 0).clicked() {
                        ui.ctx().copy_text(id.to_string());
                        ctx.toast(t!("SteamID copied"));
                    }
                });
            });
        });
        let rect = ui.max_rect();
        ui.painter().hline(rect.x_range(), ui.cursor().top(), Stroke::new(1.0, t.border));
        egui::Frame::new().inner_margin(Margin::symmetric(24, 12)).show(ui, |ui| {
            let h = ui.available_height();
            if let Some(a) = chat_body(ui, t, ctx.state, &client_of(ctx), id, &mut self.input, h, false) {
                ctx.act(a);
            }
        });
    }
}

/// Extensions reach the client through `Ctx::send`; chat_body takes a
/// `Client` so the overlay can share it. This adapter wraps `Ctx`.
fn client_of<'a, 'b>(ctx: &'a Ctx<'b>) -> CtxSender<'a, 'b> {
    CtxSender(ctx)
}

pub struct CtxSender<'a, 'b>(&'a Ctx<'b>);

pub trait Sender {
    fn send(&self, cmd: Command);
}
impl Sender for CtxSender<'_, '_> {
    fn send(&self, cmd: Command) {
        self.0.send(cmd);
    }
}
impl Sender for Client {
    fn send(&self, cmd: Command) {
        Client::send(self, cmd);
    }
}

/// What can be attached to a chat.
#[derive(Clone, Copy)]
pub(crate) enum Attach {
    Image,
    LastScreenshot,
    TradeOfferUrl,
}

/// The button with what else can go into a chat, and the picture that waits over
/// `composer`, the box with the field `id` in it.
#[allow(clippy::too_many_arguments)]
pub(super) fn chat_attachment_menu(ui: &mut Ui, t: &Theme, state: &State, client: &impl Sender, recipient: ChatRecipient, in_overlay: bool, id: egui::Id, input: &mut String, composer: Rect) {
    let button = w::icon_button(ui, t, icons::PAPERCLIP, t!("Attachments"), false, 0);
    let selection = egui::Popup::menu(&button).show(|ui| {
        if w::button(ui, t, Some(icons::IMAGE), t!("Upload an image"), w::Kind::Ghost, w::Size::Sm).clicked() {
            ui.close();
            return Some(Attach::Image);
        }
        if w::button(ui, t, Some(icons::CAMERA), t!("Upload last screenshot"), w::Kind::Ghost, w::Size::Sm).clicked() {
            ui.close();
            return Some(Attach::LastScreenshot);
        }
        if w::button(ui, t, Some(icons::LINK), t!("Share your trade offer URL"), w::Kind::Ghost, w::Size::Sm).clicked() {
            ui.close();
            return Some(Attach::TradeOfferUrl);
        }
        None
    });
    attach(ui, t, state, client, recipient, in_overlay, selection.and_then(|r| r.inner), id, input);
    outgoing::show(ui, t, state, client, recipient, id, composer.left_top() - vec2(0.0, 8.0));
}

/// The button with the emoticon picker. Returns the command for a sticker or an
/// effect that was chosen; an emoticon goes into the field.
pub(super) fn emoticon_menu(ui: &mut Ui, t: &Theme, state: &State, client: &impl Sender, field: egui::Id, input: &mut String) -> Option<String> {
    let button = w::icon_button(ui, t, icons::SMILEY, t!("Emoticon Picker"), false, 0);
    let picked = picker::popup(&button, t, state, client, true)?;
    if let Picked::Emoticon(name) = &picked {
        picker::insert(ui.ctx(), field, input, &format!(":{name}:"), None);
    }
    picked.message()
}

/// Gets what was `picked`: a picture waits over the field, see [`outgoing`], and
/// the address for trades goes into the field `id`. Call it on every frame.
#[allow(clippy::too_many_arguments)]
pub(crate) fn attach(ui: &mut Ui, t: &Theme, state: &State, client: &impl Sender, recipient: ChatRecipient, in_overlay: bool, picked: Option<Attach>, id: egui::Id, input: &mut String) {
    let picker_id = ui.scope_id().with(("chat-attachment", recipient, "image-picker"));
    // One wish for all chats, for a while: the address holds a secret, and must not
    // go into a chat where nobody waits for it any more.
    let wants_url = egui::Id::unique("chat-wants-trade-url");
    let now = ui.input(|i| i.time);
    let from = match picked {
        Some(Attach::Image) if in_overlay => {
            ui.data_mut(|d| d.insert_temp(picker_id, ImagePicker::new()));
            None
        }
        Some(Attach::Image) => outgoing::choose(),
        Some(Attach::LastScreenshot) => Some(outgoing::From::LastScreenshot),
        Some(Attach::TradeOfferUrl) => {
            if state.trade_offer_url.is_none() {
                client.send(Command::LoadTradeOfferUrl);
            }
            ui.data_mut(|d| d.insert_temp(wants_url, (id, now)));
            None
        }
        None => None,
    };
    if let Some(from) = from {
        outgoing::offer(ui.ctx(), state, recipient, from);
    }
    if let Some(url) = &state.trade_offer_url
        && ui.data(|d| d.get_temp::<(egui::Id, f64)>(wants_url)).is_some_and(|(field, asked)| field == id && now - asked < 20.0)
    {
        ui.data_mut(|d| d.remove::<(egui::Id, f64)>(wants_url));
        picker::insert(ui.ctx(), id, input, url, None);
    }
    if let Some(picker) = ui.data_mut(|d| d.remove_temp::<ImagePicker>(picker_id))
        && let Some(path) = picker.show(ui, t, picker_id)
    {
        outgoing::offer(ui.ctx(), state, recipient, outgoing::From::File(path));
        ui.ctx().request_repaint();
    }
}

/// Message list plus composer. Used by Community, the Friends window and
/// the overlay. Returns a game invite the user chose to join.
pub fn chat_body(ui: &mut Ui, t: &Theme, state: &State, client: &impl Sender, friend: SteamId, input: &mut String, height: f32, in_overlay: bool) -> Option<Action> {
    if ui::steam(t) && let Some(join) = crate::steam::chat::body(ui, t, state, client, friend, input, height, in_overlay) {
        return join;
    }
    let empty = Vec::new();
    let loaded = state.chats.get(&friend);
    let msgs = loaded.unwrap_or(&empty);
    let mut join = None;
    // The messages get exactly what the composer (measured last frame)
    // leaves, so the whole thing never needs more than `height`. Inside a
    // resizable window, needing even a little more made it grow every frame.
    let composer_id = ui.scope_id().with(("chat-composer", friend));
    let composer = ui.data(|d| d.get_temp::<f32>(composer_id)).unwrap_or(46.0);
    let gap = 8.0;
    let spacing = ui.spacing().item_spacing.y;
    let list = (height - composer - gap - spacing).floor().max(40.0);
    let place = egui::ScrollArea::vertical()
        .id_salt(("chat", friend))
        .max_height(list)
        .min_scrolled_height(list)
        .auto_shrink([false, false])
        .stick_to_bottom(true)
        .show(ui, |ui| {
            if msgs.is_empty() {
                w::empty(ui, t, icons::CHAT, t!("No messages yet"), t!("Say hi!"));
            }
            let mut last: Option<(SteamId, u64)> = None;
            for m in msgs {
                let parts = super::chat_render::kept_parts(ui.ctx(), &m.raw, &m.text);
                // Nothing to show (e.g. markup we don't draw): skip it.
                if parts.is_empty() && m.media.is_empty() && m.invite.is_none() && m.group_invite.is_none() {
                    continue;
                }
                let id = ui.scope_id().with(("message", m.time, m.ordinal));
                let new_group = last.is_none_or(|(from, time)| from != m.from || m.time.saturating_sub(time) > 300);
                if new_group {
                    ui.add_space(10.0);
                    let p = state.persona(m.from);
                    let name = if p.name.is_empty() { t!("You").to_string() } else { p.name };
                    let color = if m.from == state.steam_id { t.accent } else { t.text };
                    chat_message_group(ui, t, p.avatar_hash.as_deref(), (name, color, m.time), |ui| {
                        super::chat_render::with_ids(ui, id, |ui| message(ui, t, state, client, m, &parts, &mut join));
                    });
                } else {
                    chat_message_continuation(ui, |ui| {
                        super::chat_render::with_ids(ui, id, |ui| message(ui, t, state, client, m, &parts, &mut join));
                    });
                }
                last = Some((m.from, m.time));
            }
            if state.is_typing(friend) {
                ui.add_space(6.0);
                ui.label(w::text(t!("{name} is typing…", name = state.persona(friend).name), 12.5, t.text_faint).italics());
                ui.ctx().request_repaint_after(std::time::Duration::from_secs(1));
            }
        })
        .inner_rect;
    outgoing::drop_hint(ui, t, place);
    crate::steam::chat_report::show(ui.ctx(), t, state, client, Some(ChatRecipient::Friend(friend)));
    effects::follow(ui, ui.scope_id().with(("chat-effects", friend)), place, loaded.is_some(), msgs.iter().map(|m| ((m.time, m.ordinal), &m.raw[..])));
    ui.add_space(gap);
    let r = egui::Frame::new()
        .fill(t.raised)
        .stroke(Stroke::new(1.0, t.border))
        .corner_radius(t.corner())
        .inner_margin(Margin::symmetric(12, 8))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                let before = input.len();
                let field = ui.scope_id().with(("chat-field", friend));
                outgoing::incoming(ui, state, ChatRecipient::Friend(friend), field, ui.clip_rect());
                let names = Completion::keys(ui, state, client, field, input);
                let r = ui.add(
                    egui::TextEdit::singleline(input)
                        .id(field)
                        .hint_text(w::text(t!("Message {name}", name = state.persona(friend).name), 14.0, t.text_faint))
                        .font(w::font(14.5))
                        .frame(egui::Frame::NONE)
                        .desired_width((ui.available_width() - 120.0).max(0.0)),
                ).with_edit_menu();
                if input.len() > before && before == 0 {
                    client.send(Command::Typing { to: friend });
                }
                let send = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                let picked = emoticon_menu(ui, t, state, client, field, input);
                let command = names.show(ui, t, field, input, r.rect.expand2(vec2(0.0, 8.0)));
                for text in picked.into_iter().chain(command) {
                    client.send(Command::SendMessage { to: friend, text });
                }
                chat_attachment_menu(ui, t, state, client, ChatRecipient::Friend(friend), in_overlay, field, input, r.rect);
                let clicked = w::icon_button(ui, t, icons::SEND, t!("Send"), false, 0).clicked();
                if (send || clicked) && !input.trim().is_empty() {
                    client.send(Command::SendMessage { to: friend, text: input.trim().to_string() });
                    input.clear();
                    r.request_focus();
                }
            });
        });
    let measured = r.response.rect.height();
    if (measured - composer).abs() > 0.5 {
        ui.data_mut(|d| d.insert_temp(composer_id, measured));
        ui.ctx().request_repaint();
    }
    join
}

const CHAT_AVATAR_SIZE: i8 = 34;
const CHAT_AVATAR_GAP: i8 = 10;

pub(super) fn chat_message_group(
    ui: &mut Ui,
    t: &Theme,
    avatar_hash: Option<&str>,
    (name, color, time): (String, egui::Color32, u64),
    body: impl FnOnce(&mut Ui),
) {
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = f32::from(CHAT_AVATAR_GAP);
        w::avatar(ui, t, &art::avatar(avatar_hash), f32::from(CHAT_AVATAR_SIZE), None);
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 4.0;
            egui::Frame::new().inner_margin(Margin { top: 2, ..Margin::ZERO }).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    ui.label(w::text_semibold(name, 14.0, color));
                    ui.label(w::text(format_time(time), 11.5, t.text_faint));
                });
            });
            body(ui);
        });
    });
}

pub(super) fn chat_message_continuation(ui: &mut Ui, body: impl FnOnce(&mut Ui)) {
    egui::Frame::new()
        .inner_margin(Margin { left: CHAT_AVATAR_SIZE + CHAT_AVATAR_GAP, ..Margin::ZERO })
        .show(ui, body);
}

/// The entry that reports a message of somebody else.
pub(super) fn report_entry(ui: &mut Ui, state: &State, to: ChatRecipient, from: SteamId, message: (u32, u32)) {
    if from != state.steam_id && ui.button(format!("{}  {}", icons::WARNING, t!("Report|steam"))).clicked() {
        crate::steam::chat_report::ask(ui.ctx(), state.steam_id, to, from, message);
        ui.close();
    }
}

/// One message: its text, media previews, reactions, plus any game invite or group chat invite card.
fn message(ui: &mut Ui, t: &Theme, state: &State, client: &impl Sender, m: &model::ChatMessage, parts: &[model::chat::Part], join: &mut Option<Action>) {
    let react = |reaction: Option<(i32, String, bool)>| {
        if let Some((reaction_type, reaction, add)) = reaction {
            client.send(Command::UpdateFriendReaction { friend: m.friend, timestamp: m.time as u32, ordinal: m.ordinal, reaction_type, reaction, add });
        }
    };
    let menu = |ui: &mut Ui| {
        react(picker::reaction_entries(ui, t, state, client, &m.reactions));
        let copied = super::chat_render::copied(parts, &m.text, &m.media, &state.persona(m.from).display_name());
        super::chat_render::context_menu_items(ui, copied, &m.text, &m.media);
        report_entry(ui, state, ChatRecipient::Friend(m.friend), m.from, (m.time as u32, m.ordinal));
    };
    let mut said = None;
    if !(m.invite.is_some() && m.text.contains("steam://run/")) {
        said = super::chat_render::render_said(ui, t, state, parts, m.from);
    }
    super::chat_render::render_media(ui, t, &m.media);
    if said.is_none() && !m.media.is_empty() {
        said = Some(ui.allocate_exact_size(vec2(1.0, 1.0), Sense::click()).1);
    }
    if let Some(said) = said {
        said.context_menu(menu);
    }
    if let Some(inv) = &m.invite {
        game_invite_card(ui, t, state, inv, m.from, join);
    }
    if let Some(ginv) = &m.group_invite {
        group_chat::invite_card(ui, t, state, client, ginv, m.from == state.steam_id, join);
    }
    react(picker::reactions(ui, t, state, client, &m.reactions, &picker::Whose::Friend(m.friend)));
}

/// What the button of an invitation does: connect to the friend's computer for
/// Remote Play Together, or else start one's own copy of the game.
pub(crate) fn accept_invite(inv: &model::GameInvite, from: model::SteamId) -> Action {
    match inv.remote_play_path(from) {
        Some(path) => Action::HandOver(client::Errand::RemotePlay(path)),
        None => Action::JoinGame { app_id: inv.app_id, friend: from, connect: inv.connect.clone() },
    }
}

pub(crate) fn game_invite_card(ui: &mut Ui, t: &Theme, state: &State, inv: &model::GameInvite, from: model::SteamId, join: &mut Option<Action>) {
    let mine = from == state.steam_id;
    let remote = inv.remoteplay.is_some();
    let name = state.app_name(inv.app_id).map(String::from).unwrap_or_else(|| t!("App {id}", id = inv.app_id).to_string());
    let width = ui.available_width().min(380.0);
    egui::Frame::new()
        .fill(t.raised)
        .stroke(Stroke::new(1.0, t.border))
        .corner_radius(t.corner())
        .inner_margin(Margin::same(8))
        .show(ui, |ui| {
            ui.set_width((width - 16.0).max(0.0));
            ui.horizontal(|ui| {
                let (r, _) = ui.allocate_exact_size(vec2(107.0, 50.0), Sense::hover());
                w::image_or_title(ui, t, r, &art::header(inv.app_id), &name, t.corner_small());
                ui.add_space(4.0);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    let head = match (mine, remote) {
                        (true, false) => t!("YOU SENT A GAME INVITE"),
                        (true, true) => t!("YOU SENT A REMOTE PLAY TOGETHER INVITE"),
                        (false, false) => t!("INVITED YOU TO PLAY"),
                        (false, true) => t!("WANTS TO PLAY OVER REMOTE PLAY TOGETHER"),
                    };
                    ui.label(w::text_bold(head, 10.5, t.text_faint));
                    ui.add(egui::Label::new(w::text_bold(&name, 14.0, t.text)).truncate());
                    if !mine {
                        let label = if remote { t!("Connect") } else if inv.connect.is_empty() { t!("Play") } else { t!("Join game") };
                        if w::button(ui, t, Some(icons::PLAY), label, w::Kind::Primary, w::Size::Sm).clicked() {
                            *join = Some(accept_invite(inv, from));
                        }
                    }
                });
            });
        });
}

pub(crate) fn format_time(unix: u64) -> String {
    if unix == 0 {
        return String::new();
    }
    ui::ago(unix)
}

/// Compact friend list for the Community sidebar.
fn friend_list(ui: &mut Ui, t: &Theme, state: &State, filter: &str, selected: Option<SteamId>) -> Option<SteamId> {
    let f = filter.to_lowercase();
    let mut list = state.friend_list();
    list.retain(|p| f.is_empty() || p.name.to_lowercase().contains(&f));
    // Unread first, then in game, online, offline.
    list.sort_by_key(|p| {
        let unread = state.unread.get(&p.steam_id).copied().unwrap_or(0);
        (unread == 0, !p.in_game(), p.state == PersonaState::Offline, p.name.to_lowercase())
    });
    let mut clicked = None;
    egui::ScrollArea::vertical().id_salt("community-list").auto_shrink([false, false]).show(ui, |ui| {
        if list.is_empty() {
            ui.label(w::text(t!("No friends to show"), 13.0, t.text_faint));
        }
        for p in &list {
            let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 50.0), Sense::click());
            let hover = ui.ctx().animate_bool_with_time(resp.id, resp.hovered(), 0.1);
            if selected == Some(p.steam_id) {
                ui.painter().rect_filled(rect, t.corner_small(), t.surface_hover);
            } else if hover > 0.0 {
                ui.painter().rect_filled(rect, t.corner_small(), w::mix(egui::Color32::TRANSPARENT, t.surface, hover));
            }
            let mut c = ui.new_child(egui::UiBuilder::new().max_rect(rect.shrink2(vec2(6.0, 6.0))).layout(Layout::left_to_right(Align::Center)));
            w::avatar(&mut c, t, &art::avatar(p.avatar_hash.as_deref()), 36.0, Some(crate::shell::status_color(t, p)));
            c.add_space(8.0);
            c.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 1.0;
                ui.add_space(2.0);
                let off = p.state == PersonaState::Offline;
                ui.add(egui::Label::new(w::text_medium(&p.name, 14.0, if off { t.text_faint } else { t.text })).truncate());
                let status = if state.is_typing(p.steam_id) {
                    "typing…".to_string()
                } else if let Some((m, invite)) = state.chats.get(&p.steam_id).and_then(|c| c.last()).and_then(|m| Some((m, m.invite.as_ref()?))).filter(|(m, _)| m.text.is_empty()) {
                    crate::steam::game_invite::notice(state, invite, m.from, &p.display_name())
                } else if let Some(m) = state.chats.get(&p.steam_id).and_then(|c| c.last()) {
                    super::chat_render::toast_preview(&m.raw, &m.text, &m.media, &state.persona(m.from).display_name())
                } else {
                    crate::shell::status_text(state, p)
                };
                ui.add(egui::Label::new(w::text(status, 12.0, t.text_dim)).truncate());
            });
            if let Some(n) = state.unread.get(&p.steam_id).filter(|n| **n > 0) {
                let cc = rect.right_center() - vec2(16.0, 0.0);
                ui.painter().circle_filled(cc, 9.0, t.accent);
                ui.painter().text(cc, egui::Align2::CENTER_CENTER, n.min(&99).to_string(), w::font_bold(10.0), t.on_accent);
            }
            if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                clicked = Some(p.steam_id);
            }
        }
    });
    clicked
}

impl Community {
    /// The friends page, laid out like Steam's: a menu on the left and the
    /// friends in a grid, grouped by in game / online / offline.
    fn overview(&mut self, ui: &mut Ui, t: &Theme, ctx: &mut Ctx) {
        let state = ctx.state;
        let count = |rel: model::Relationship| state.friends.values().filter(|r| **r == rel).count();
        let group_invites = state.clans.values().filter(|r| **r == client::community_actions::ClanRelationship::Invited).count();
        let (friends_n, invites_n) = (count(model::Relationship::Friend), count(model::Relationship::RequestRecipient) + group_invites);
        let blocked_n = state.friends.values().filter(|r| matches!(r, model::Relationship::Blocked | model::Relationship::Ignored)).count();
        egui::Frame::new().inner_margin(Margin::same(28)).show(ui, |ui| {
            ui.horizontal_top(|ui| {
                // Left menu.
                ui.allocate_ui_with_layout(vec2(220.0, ui.available_height()), Layout::top_down(Align::Min), |ui| {
                    ui.set_width(220.0);
                    ui.label(w::caption_text(&t, &format!("{}  {}", icons::USERS, w::sentence_case(t!("FRIENDS")))));
                    ui.add_space(4.0);
                    let players_n = {
                        let mut seen = HashSet::new();
                        for (id, _, _) in &state.session_coplay {
                            seen.insert(*id);
                        }
                        if let Some(Ok(list)) = &state.recent_players {
                            for p in list {
                                seen.insert(p.steam_id);
                            }
                        }
                        seen.len()
                    };
                    let items = [
                        (FriendsTab::Friends, icons::USER, t!("Your friends"), friends_n),
                        (FriendsTab::Groups, icons::USERS_THREE, t!("Group chats"), state.chat_groups.len()),
                        (FriendsTab::Players, icons::CLOCK, t!("Players"), players_n),
                        (FriendsTab::Add, icons::USER_PLUS, t!("Add a friend"), 0),
                        (FriendsTab::Invites, icons::BELL, t!("Invites"), invites_n),
                        (FriendsTab::Blocked, icons::LOCK_SIMPLE, t!("Blocked"), blocked_n),
                    ];
                    for (tab, icon, label, n) in items {
                        let (r, resp) = ui.allocate_exact_size(vec2(220.0, 34.0), Sense::click());
                        let on = self.tab == tab;
                        let hover = resp.hovered();
                        if on || hover {
                            ui.painter().rect_filled(r, t.corner_small(), if on { w::active_fill(t) } else { t.raised });
                        }
                        let c = if on { t.accent } else if hover { t.text } else { t.text_dim };
                        ui.painter().text(pos2(r.left() + 18.0, r.center().y), Align2::CENTER_CENTER, icon, w::font(16.0), c);
                        ui.painter().text(pos2(r.left() + 40.0, r.center().y), Align2::LEFT_CENTER, label, w::font_medium(13.5), c);
                        if n > 0 {
                            let highlight = tab == FriendsTab::Invites;
                            let txt = n.to_string();
                            let g = ui.painter().layout_no_wrap(txt, w::font_bold(11.0), if highlight { t.on_accent } else { t.text_faint });
                            let pill = Rect::from_center_size(pos2(r.right() - 10.0 - g.size().x / 2.0 - 4.0, r.center().y), g.size() + vec2(10.0, 4.0));
                            if highlight {
                                ui.painter().rect_filled(pill, CornerRadius::same(8), t.accent);
                            }
                            ui.painter().galley(pill.center() - g.size() / 2.0, g, t.text);
                        }
                        if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                            self.tab = tab;
                        }
                    }
                    ui.add_space(14.0);
                    if w::button(ui, t, Some(icons::LIGHTNING), t!("Friends activity"), w::Kind::Secondary, w::Size::Sm).clicked() {
                        ctx.navigate(super::community_home::PAGE, None);
                    }
                });
                ui.add_space(24.0);
                // Main area.
                ui.vertical(|ui| {
                    egui::ScrollArea::vertical().id_salt("friends-page").auto_shrink([false, false]).show(ui, |ui| match self.tab {
                        FriendsTab::Friends => self.friends_grid(ui, t, ctx, friends_n),
                        FriendsTab::Groups => self.groups_grid(ui, t, ctx),
                        FriendsTab::Players => self.recent_players_view(ui, t, ctx),
                        FriendsTab::Add => self.add.page(ui, t, ctx),
                        FriendsTab::Invites => self.invites(ui, t, ctx),
                        FriendsTab::Blocked => self.blocked(ui, t, ctx),
                    });
                });
            });
        });
        self.remove_dialog(ui, t, ctx);
    }

    fn groups_grid(&mut self, ui: &mut Ui, t: &Theme, ctx: &mut Ctx) {
        let groups = ctx.state.group_list();
        ui.horizontal(|ui| {
            ui.label(w::text_bold(format!("{}  {}", icons::USERS_THREE, w::sentence_case(t!("GROUP CHATS"))), 15.0, t.text));
            ui.label(w::text_bold(groups.len().to_string(), 13.0, t.accent));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if w::button(ui, t, Some(icons::PLUS), t!("Create group chat"), w::Kind::Primary, w::Size::Sm).clicked() {
                    self.group_ui.open_create();
                }
                if w::button(ui, t, Some(icons::LINK), t!("Join by invite link"), w::Kind::Secondary, w::Size::Sm).clicked() {
                    self.group_ui.open_join_link();
                }
            });
        });
        ui.add_space(12.0);
        if groups.is_empty() {
            w::empty(ui, t, icons::USERS_THREE, t!("No group chats yet"), t!("Start a group chat with friends or join via an invite link."));
            return;
        }
        for g in groups {
            let name = ctx.state.group_display_name(g);
            let unread = g.unread_count();
            egui::Frame::new().fill(t.raised).corner_radius(t.corner_small()).inner_margin(Margin::symmetric(14, 10)).show(ui, |ui| {
                ui.set_width(ui.available_width().min(720.0));
                ui.horizontal(|ui| {
                    group_chat::group_avatar(ui, t, g, &name, 42.0);
                    ui.add_space(4.0);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        ui.label(w::text_semibold(&name, 14.5, t.text));
                        let members = t!("{n} members", n = g.active_member_count.max(g.members.len() as u32));
                        let channels = t!("{n} channels", n = g.rooms.len());
                        let sub = if g.tagline.is_empty() { format!("{members} · {channels}") } else { format!("{} · {members}", g.tagline) };
                        ui.label(w::text(sub, 12.5, t.text_dim));
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if w::button(ui, t, Some(icons::CHAT), t!("Open"), w::Kind::Primary, w::Size::Sm).clicked() {
                            self.selected = Some(ChatTarget::Group(g.id));
                            self.group_ui.chat_id = None;
                        }
                        if unread > 0 {
                            w::pill(ui, &t!("{n} unread", n = unread), t.on_accent, t.accent);
                        }
                    });
                });
            });
            ui.add_space(8.0);
        }
    }

    fn friends_grid(&mut self, ui: &mut Ui, t: &Theme, ctx: &mut Ctx, total: usize) {
        ui.horizontal(|ui| {
            ui.label(w::text_bold(format!("{}  {}", icons::USER, w::sentence_case(t!("YOUR FRIENDS"))), 15.0, t.text));
            ui.label(w::text_bold(total.to_string(), 13.0, t.accent));
        });
        ui.add_space(8.0);
        w::search(ui, t, &mut self.search, &t!("Search friends by name or game"), 420.0);
        ui.add_space(14.0);
        let q = self.search.trim().to_lowercase();
        let all: Vec<model::Persona> = ctx
            .state
            .friend_list()
            .into_iter()
            .filter(|p| q.is_empty() || p.name.to_lowercase().contains(&q) || p.game_name.as_deref().unwrap_or_default().to_lowercase().contains(&q))
            .collect();
        let in_game: Vec<_> = all.iter().filter(|p| p.in_game()).cloned().collect();
        let online: Vec<_> = all.iter().filter(|p| !p.in_game() && p.state != PersonaState::Offline).cloned().collect();
        let offline: Vec<_> = all.iter().filter(|p| !p.in_game() && p.state == PersonaState::Offline).cloned().collect();
        if all.is_empty() {
            ui.label(w::text(t!("No friends match."), 13.5, t.text_faint));
        }
        for (title, list) in [(t!("IN GAME"), in_game), (t!("ONLINE"), online), (t!("OFFLINE"), offline)] {
            if list.is_empty() {
                continue;
            }
            ui.label(w::caption_text(t, &format!("{title} · {}", list.len())));
            ui.add_space(8.0);
            // Cards fill the row edge to edge, like the library's shelves.
            let gap = 10.0;
            let avail = ui.available_width();
            let cols = (((avail + gap) / (280.0 + gap)).floor() as usize).max(1);
            let card = vec2(((avail - gap * (cols - 1) as f32) / cols as f32).floor(), 56.0);
            for row in list.chunks(cols) {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = gap;
                    for p in row {
                        self.friend_card(ui, t, ctx, p, card);
                    }
                });
                ui.add_space(gap);
            }
            ui.add_space(10.0);
        }
    }

    fn friend_card(&mut self, ui: &mut Ui, t: &Theme, ctx: &mut Ctx, p: &model::Persona, size: egui::Vec2) {
        let (r, resp) = ui.allocate_exact_size(size, Sense::click());
        let hover = ui.ctx().animate_bool_with_time(resp.id, resp.hovered(), 0.1);
        let color = crate::shell::status_color(t, p);
        let offline = p.state == PersonaState::Offline;
        // NEVKO card: one flat fill, the avatar inset with a status dot (no
        // colored stripe down the side).
        let fill = w::mix(t.raised, t.surface_hover, hover);
        ui.painter().rect_filled(r, t.corner_small(), fill);
        let side = size.y - 16.0;
        let av = Rect::from_min_size(r.min + vec2(8.0, 8.0), vec2(side, side));
        let ar = CornerRadius::same(6);
        if !w::paint_cover(ui, av, &art::avatar(p.avatar_hash.as_deref()), ar) {
            w::skeleton(ui, t, av, ar);
        }
        if offline {
            ui.painter().rect_filled(av, ar, egui::Color32::from_black_alpha(110));
        }
        let dot = av.right_bottom() - vec2(1.0, 1.0);
        ui.painter().circle_filled(dot, 6.0, fill);
        ui.painter().circle_filled(dot, 4.0, color);
        let x = av.right() + 12.0;
        let max_w = r.right() - x - 8.0;
        let fit = |text: String, font: egui::FontId, c: egui::Color32| {
            let mut job = egui::text::LayoutJob::simple_singleline(text, font, c);
            job.wrap = egui::text::TextWrapping::truncate_at_width(max_w);
            ui.painter().layout_job(job)
        };
        let name_color = if p.in_game() { t.in_game } else if offline { t.text_dim } else { t.accent };
        let name = fit(p.name.clone(), w::font_semibold(14.0), name_color);
        let status = fit(crate::shell::status_text(ctx.state, p), w::font(12.0), if offline { t.text_faint } else { color });
        ui.painter().galley(pos2(x, r.top() + 10.0), name, name_color);
        ui.painter().galley(pos2(x, r.top() + 30.0), status, color);
        let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
        if resp.clicked() {
            ctx.act(Action::OpenChat(p.steam_id));
        }
        resp.context_menu(|ui| {
            if ui.button(format!("{}   {}", icons::CHAT, t!("Send a message"))).clicked() {
                ctx.act(Action::OpenChat(p.steam_id));
                ui.close();
            }
            if ui.button(format!("{}   {}", icons::USER_CIRCLE, t!("View profile"))).clicked() {
                ctx.navigate("profile", Some(p.steam_id.to_string()));
                ui.close();
            }
            if ui.button(format!("{}   {}", icons::BACKPACK, t!("Inventory"))).clicked() {
                ctx.navigate("inventory", Some(p.steam_id.to_string()));
                ui.close();
            }
            ui.separator();
            if ui.button(format!("{}   {}", icons::X, t!("Remove friend…"))).clicked() {
                self.remove_confirm = Some(p.steam_id);
                ui.close();
            }
        });
    }

    fn remove_dialog(&mut self, ui: &mut Ui, t: &Theme, ctx: &mut Ctx) {
        let Some(id) = self.remove_confirm else { return };
        let name = ctx.state.persona(id).name;
        let mut done = false;
        ui::widgets::modal(ui.ctx(), egui::Id::unique(("remove-friend", id))).show(ui.ctx(), |ui| {
            ui.set_width(360.0);
            ui.label(w::text_bold(t!("Remove {name} from friends?", name = name), 17.0, t.text));
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if w::button(ui, t, Some(icons::X), t!("Remove friend"), w::Kind::Danger, w::Size::Md).clicked() {
                    ctx.send(client::Command::RemoveFriend { steam_id: id });
                    done = true;
                }
                if w::button(ui, t, None, t!("Cancel"), w::Kind::Ghost, w::Size::Md).clicked() {
                    done = true;
                }
            });
        });
        if done {
            self.remove_confirm = None;
        }
    }

    fn invites(&mut self, ui: &mut Ui, t: &Theme, ctx: &mut Ctx) {
        let pick = |rel: model::Relationship| -> Vec<model::Persona> { ctx.state.friends.iter().filter(|(_, r)| **r == rel).map(|(id, _)| ctx.state.persona(*id)).collect() };
        let received = pick(model::Relationship::RequestRecipient);
        let sent = pick(model::Relationship::RequestInitiator);
        ui.label(w::text_bold(t!("Invites"), 20.0, t.text));
        ui.add_space(10.0);
        let groups = super::hub::group::invitations(ctx.state);
        if received.is_empty() && sent.is_empty() && groups.is_empty() {
            ui.label(w::text(t!("No pending invites."), 13.5, t.text_faint));
        }
        if !groups.is_empty() {
            ui.label(w::text_bold(format!("{}  ·  {}", t!("Incoming Steam Group Invites").to_uppercase(), groups.len()), 11.5, t.text_faint));
            ui.add_space(6.0);
        }
        for id in groups {
            let group = ctx.state.persona(id);
            let (waiting, lost) = super::hub::group::changing(ui.ctx(), ctx.state, id);
            lost.into_iter().for_each(|why| ctx.toast(i18n::tr_dyn(why)));
            egui::Frame::new().fill(t.surface).corner_radius(CornerRadius::same(4)).inner_margin(Margin::symmetric(10, 8)).show(ui, |ui| {
                ui.set_width(ui.available_width().min(720.0));
                ui.horizontal(|ui| {
                    w::avatar(ui, t, &art::avatar(group.avatar_hash.as_deref()), 36.0, None);
                    ui.label(w::text_semibold(super::hub::group::name_of(ctx.state, id), 14.0, t.text));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        for (accept, icon, label, kind) in [(false, icons::X, t!("Ignore"), w::Kind::Ghost), (true, icons::CHECK, t!("Accept"), w::Kind::Primary)] {
                            let clicked = ui.add_enabled_ui(!waiting, |ui| w::button(ui, t, Some(icon), label, kind, w::Size::Sm).clicked()).inner;
                            if clicked && let Some(command) = super::hub::group::change_place(ctx.state, id, client::hub::Request::AnswerGroupInvite { group: id, accept }) {
                                ctx.send(command);
                            }
                        }
                        if w::button(ui, t, Some(icons::USERS_THREE), t!("Group page"), w::Kind::Secondary, w::Size::Sm).clicked() {
                            ctx.navigate("group", Some(id.to_string()));
                        }
                    });
                });
            });
            ui.add_space(6.0);
        }
        for (title, list, incoming) in [(t!("RECEIVED"), received, true), (t!("SENT"), sent, false)] {
            if list.is_empty() {
                continue;
            }
            ui.label(w::text_bold(format!("{title}  ·  {}", list.len()), 11.5, t.text_faint));
            ui.add_space(6.0);
            for p in &list {
                egui::Frame::new().fill(t.surface).corner_radius(CornerRadius::same(4)).inner_margin(Margin::symmetric(10, 8)).show(ui, |ui| {
                    ui.set_width(ui.available_width().min(720.0));
                    ui.horizontal(|ui| {
                        w::avatar(ui, t, &art::avatar(p.avatar_hash.as_deref()), 36.0, None);
                        let name = if p.name.is_empty() { p.steam_id.to_string() } else { p.name.clone() };
                        ui.label(w::text_semibold(name, 14.0, t.text));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            // The row of a group that was answered is gone, and this one may stand in its place.
                            if incoming && let Some(left) = super::hub::group::settling(ctx.state) {
                                ui.ctx().request_repaint_after(left);
                                ui.disable();
                            }
                            if incoming {
                                if w::button(ui, t, Some(icons::X), t!("Ignore"), w::Kind::Ghost, w::Size::Sm).clicked() {
                                    ctx.send(client::Command::RemoveFriend { steam_id: p.steam_id });
                                }
                                if w::button(ui, t, Some(icons::CHECK), t!("Accept"), w::Kind::Primary, w::Size::Sm).clicked() {
                                    ctx.send(client::Command::AddFriend { steam_id: p.steam_id });
                                }
                            } else if w::button(ui, t, Some(icons::X), t!("Cancel invite"), w::Kind::Ghost, w::Size::Sm).clicked() {
                                ctx.send(client::Command::RemoveFriend { steam_id: p.steam_id });
                            }
                            if w::button(ui, t, Some(icons::USER_CIRCLE), t!("Profile"), w::Kind::Secondary, w::Size::Sm).clicked() {
                                ctx.navigate("profile", Some(p.steam_id.to_string()));
                            }
                        });
                    });
                });
                ui.add_space(6.0);
            }
            ui.add_space(10.0);
        }
    }

    fn blocked(&mut self, ui: &mut Ui, t: &Theme, ctx: &mut Ctx) {
        ui.label(w::text_bold(t!("Blocked"), 20.0, t.text));
        ui.label(w::text(t!("They can't message you or send invites."), 13.0, t.text_dim));
        ui.add_space(10.0);
        let list: Vec<model::Persona> = ctx.state.friends.iter().filter(|(_, r)| matches!(r, model::Relationship::Blocked | model::Relationship::Ignored)).map(|(id, _)| ctx.state.persona(*id)).collect();
        if list.is_empty() {
            ui.label(w::text(t!("You haven't blocked anyone."), 13.5, t.text_faint));
        }
        for p in &list {
            ui.horizontal(|ui| {
                w::avatar(ui, t, &art::avatar(p.avatar_hash.as_deref()), 32.0, None);
                let name = if p.name.is_empty() { p.steam_id.to_string() } else { p.name.clone() };
                ui.label(w::text_semibold(name, 13.5, t.text));
                if ui.link(w::text(t!("Profile"), 12.5, t.accent)).clicked() {
                    ctx.navigate("profile", Some(p.steam_id.to_string()));
                }
            });
            ui.add_space(4.0);
        }
    }

    fn recent_players_view(&mut self, ui: &mut Ui, t: &Theme, ctx: &mut Ctx) {
        if !self.players_loaded && ctx.state.online() {
            self.players_loaded = true;
            ctx.send(Command::LoadRecentPlayers);
        }
        ui.horizontal(|ui| {
            ui.label(w::text_bold(t!("Players"), 20.0, t.text));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if w::button(ui, t, Some(icons::REFRESH), t!("Refresh"), w::Kind::Secondary, w::Size::Sm).clicked() && ctx.state.online() {
                    ctx.send(Command::LoadRecentPlayers);
                }
            });
        });
        ui.label(w::text(t!("People you've recently played multiplayer games with."), 13.0, t.text_dim));
        ui.add_space(10.0);

        let mut rows: Vec<model::RecentPlayer> = Vec::new();
        let mut seen = HashSet::new();
        for (steam_id, app_id, ts) in &ctx.state.session_coplay {
            if !seen.insert(*steam_id) {
                continue;
            }
            let p = ctx.state.persona(*steam_id);
            let game_name = ctx.state.app_name(*app_id).map(String::from).unwrap_or_else(|| format!("App {app_id}"));
            rows.push(model::RecentPlayer {
                steam_id: *steam_id,
                name: if p.name.is_empty() { steam_id.to_string() } else { p.name },
                avatar: art::avatar(p.avatar_hash.as_deref()),
                app_id: Some(*app_id),
                game_name,
                played_at: if *ts > 0 { ui::date(*ts) } else { t!("Current session").to_string() },
            });
        }
        if let Some(Ok(list)) = &ctx.state.recent_players {
            for r in list {
                if seen.insert(r.steam_id) {
                    rows.push(r.clone());
                }
            }
        }

        if let Some(Err(e)) = &ctx.state.recent_players
            && rows.is_empty()
        {
            ui.label(w::text(i18n::tr_dyn(e), 13.5, t.danger));
            return;
        }
        if rows.is_empty() {
            let msg = if ctx.state.recent_players.is_none() && ctx.state.online() {
                t!("Loading recent players…")
            } else {
                t!("No recent co-op or multiplayer players recorded yet.")
            };
            ui.label(w::text(msg, 13.5, t.text_faint));
            return;
        }

        for r in &rows {
            let is_friend = ctx.state.friends.get(&r.steam_id).is_some_and(|rel| *rel == model::Relationship::Friend);
            let p = ctx.state.persona(r.steam_id);
            let avatar = p.avatar_hash.as_deref().map(|h| art::avatar(Some(h))).unwrap_or_else(|| r.avatar.clone());
            let display = if !p.name.is_empty() { &p.name } else if !r.name.is_empty() { &r.name } else { &r.steam_id.to_string() };
            egui::Frame::new()
                .fill(t.raised)
                .corner_radius(t.corner_small())
                .inner_margin(Margin::symmetric(12, 8))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        w::avatar(ui, t, &avatar, 36.0, None);
                        ui.add_space(6.0);
                        ui.vertical(|ui| {
                            ui.label(w::text_semibold(display, 13.5, t.text));
                            let mut sub = Vec::new();
                            if !r.game_name.is_empty() {
                                sub.push(r.game_name.clone());
                            }
                            if !r.played_at.is_empty() {
                                sub.push(r.played_at.clone());
                            }
                            if !sub.is_empty() {
                                ui.label(w::text(sub.join(" · "), 12.0, t.text_dim));
                            }
                        });
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if w::button(ui, t, Some(icons::USER_CIRCLE), t!("Profile"), w::Kind::Ghost, w::Size::Sm).clicked() {
                                ctx.navigate("profile", Some(r.steam_id.to_string()));
                            }
                            if is_friend {
                                if w::button(ui, t, Some(icons::CHAT), t!("Message"), w::Kind::Secondary, w::Size::Sm).clicked() {
                                    ctx.act(Action::OpenChat(r.steam_id));
                                }
                            } else if w::button(ui, t, Some(icons::USER_PLUS), t!("Add friend"), w::Kind::Secondary, w::Size::Sm).clicked() {
                                ctx.send(Command::AddFriend { steam_id: r.steam_id });
                            }
                        });
                    });
                });
            ui.add_space(6.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct NoSend;
    impl Sender for NoSend {
        fn send(&self, _: Command) {}
    }

    #[test]
    fn chat_follow_up_messages_share_the_first_messages_left_edge() {
        let ctx = egui::Context::default();
        let t = Theme::default();
        for spacing in [0.0, 8.0] {
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    ui.spacing_mut().item_spacing.x = spacing;
                    let mut first = 0.0;
                    chat_message_group(ui, &t, None, ("sender".into(), t.text, 1_700_000_000), |ui| {
                        first = ui.label("first").rect.left();
                    });
                    for line in ["second", "third"] {
                        chat_message_continuation(ui, |ui| {
                            assert_eq!(first, ui.label(line).rect.left());
                        });
                    }
                });
            });
            output.textures_delta.clear();
        }
    }

    /// What a chat of the default theme shows and sends.
    struct Chat {
        ctx: egui::Context,
        state: State,
        input: String,
        time: f64,
        sent: std::cell::RefCell<Vec<String>>,
    }

    struct Into<'a>(&'a std::cell::RefCell<Vec<String>>);
    impl Sender for Into<'_> {
        fn send(&self, cmd: Command) {
            self.0.borrow_mut().push(format!("{cmd:?}"));
        }
    }

    impl Chat {
        fn new(messages: Vec<model::ChatMessage>) -> Self {
            let ctx = egui::Context::default();
            egui_extras::install_image_loaders(&ctx);
            ui::install_fonts(&ctx);
            Theme::default().apply(&ctx);
            let mut state = State { steam_id: 1, ..Default::default() };
            state.personas.insert(2, model::Persona { steam_id: 2, name: "Wren".into(), ..Default::default() });
            state.chats.insert(2, messages);
            Self { ctx, state, input: String::new(), time: 0.0, sent: Default::default() }
        }

        fn frame(&mut self, events: Vec<egui::Event>) -> Vec<(String, egui::Rect)> {
            self.time += 0.1;
            let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(1000.0, 900.0))), time: Some(self.time), events, ..Default::default() };
            let mut out = self.ctx.clone().run_ui(input, |ui| _ = chat_body(ui, &Theme::default(), &self.state, &Into(&self.sent), 2, &mut self.input, 880.0, false));
            out.textures_delta.clear();
            crate::steam::settings_window::texts(&out.shapes)
        }

        fn click(&mut self, pos: egui::Pos2, button: egui::PointerButton) {
            let press = |pressed| vec![egui::Event::PointerButton { pos, button, pressed, modifiers: Default::default() }];
            for events in [vec![egui::Event::PointerMoved(pos)], vec![], press(true), press(false), vec![], vec![]] {
                self.frame(events);
            }
        }

        fn place(&mut self, text: &str) -> egui::Rect {
            let texts = self.frame(vec![]);
            texts.iter().find(|t| t.0 == text).unwrap_or_else(|| panic!("no {text} in {texts:?}")).1
        }
    }

    #[test]
    fn the_address_for_trades_goes_only_where_somebody_waits_for_it() {
        let ctx = egui::Context::default();
        let sent = Default::default();
        let mut state = State { steam_id: 1, ..Default::default() };
        let mut drafts = [String::from("half a word"), String::new()];
        let mut look = |state: &State, time: f64, chat: usize, mut picked: Option<Attach>| {
            let input = egui::RawInput { time: Some(time), ..Default::default() };
            let mut out = ctx.run_ui(input, |ui| attach(ui, &Theme::default(), state, &Into(&sent), ChatRecipient::Friend(chat as SteamId + 2), false, picked.take(), egui::Id::unique(("draft", chat)), &mut drafts[chat]));
            out.textures_delta.clear();
            drafts[chat].clone()
        };
        // Steam answers with an error the first time, and later in another chat.
        look(&state, 1.0, 0, Some(Attach::TradeOfferUrl));
        look(&state, 3.0, 1, Some(Attach::TradeOfferUrl));
        state.trade_offer_url = Some("https://steam.example/secret".into());
        assert_eq!(look(&state, 3.1, 0, None), "half a word");
        assert_eq!(look(&state, 3.2, 1, None).trim(), "https://steam.example/secret");
        // An answer that comes much later is for nobody.
        state.trade_offer_url = None;
        look(&state, 4.0, 0, Some(Attach::TradeOfferUrl));
        state.trade_offer_url = Some("https://steam.example/secret".into());
        assert_eq!(look(&state, 60.0, 0, None), "half a word");
    }

    #[test]
    fn markup_that_is_not_drawn_leaves_no_name_behind() {
        for (raw, named) in [("hello", true), (r#"[roomeffect type="snow"][/roomeffect]"#, true), (r#"[roomeffect type="later"][/roomeffect]"#, false), ("[tradeoffer id=5][/tradeoffer]", false)] {
            let mut chat = Chat::new(vec![model::ChatMessage::new(2, 2, raw, (1_700_000_000, 0))]);
            chat.frame(vec![]);
            let texts = chat.frame(vec![]);
            assert_eq!(texts.iter().any(|t| t.0 == "Wren"), named, "{raw}: {texts:?}");
        }
    }

    #[test]
    fn a_menu_keeps_its_message_when_older_ones_come() {
        // The first message of a block comes to stand under another one.
        for word in ["word4", "word6"] {
            let said = |n: u64| model::ChatMessage::new(2, 2, &format!("word{n}"), (1_700_000_000 + n, 0));
            let mut chat = Chat::new((4..8).map(said).collect());
            let owned = model::chat::Owned { name: "steamhappy".into(), ..Default::default() };
            chat.state.emoticons = Some(model::chat::Emoticons { emoticons: vec![owned], ..Default::default() });
            for _ in 0..3 {
                chat.frame(vec![]);
            }
            let at = chat.place(word).center();
            chat.click(at, egui::PointerButton::Secondary);
            let react = chat.place("React").center();
            chat.click(react, egui::PointerButton::Primary);
            chat.place("EMOTICONS");
            chat.state.apply(&client::Event::History { friend: 2, messages: (3..8).map(said).collect() });
            for _ in 0..3 {
                chat.frame(vec![]);
            }
            chat.sent.take();
            let title = chat.place("EMOTICONS");
            chat.click(egui::pos2(title.left() + 14.0, title.center().y + 17.0 + 18.0), egui::PointerButton::Primary);
            let time = 1_700_000_000 + word[4..].parse::<u64>().unwrap();
            assert_eq!(chat.sent.take(), [format!("UpdateFriendReaction {{ friend: 2, timestamp: {time}, ordinal: 0, reaction_type: 1, reaction: \":steamhappy:\", add: true }}")]);
        }
    }

    /// The chat inside a resizable window (like the overlay's) must keep the
    /// window's size; it used to grow a little every frame.
    #[test]
    fn chat_keeps_window_size() {
        let ctx = egui::Context::default();
        let t = Theme::default();
        let mut state = State::default();
        let friend: SteamId = 76561197960287930;
        state.chats.insert(friend, (0..30).map(|i| model::ChatMessage { invite: (i % 7 == 0).then(|| model::GameInvite { app_id: 477160, connect: "+connect_lobby 1".into(), ..Default::default() }), ..model::ChatMessage::new(friend, friend, &format!("message {i}"), (1_700_000_000 + i * 600, 0)) }).collect());
        let mut input = String::new();
        let mut heights = Vec::new();
        for frame in 0..40 {
            let raw = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(1920.0, 1080.0))), time: Some(frame as f64 / 60.0), ..Default::default() };
            let mut out = ctx.run_ui(raw, |ui| {
                let r = egui::Window::new("chat")
                    .title_bar(false)
                    .frame(egui::Frame::new().inner_margin(Margin::same(14)))
                    .default_pos(pos2(100.0, 100.0))
                    .default_size(vec2(440.0, 520.0))
                    .min_size(vec2(260.0, 160.0))
                    .resizable(true)
                    .show(ui.ctx(), |ui| {
                        ui.horizontal(|ui| ui.label("title"));
                        ui.separator();
                        ui.horizontal(|ui| ui.label("status"));
                        ui.add_space(6.0);
                        let h = ui.available_height();
                        let _ = chat_body(ui, &t, &state, &NoSend, friend, &mut input, h, false);
                    });
                heights.push(r.map(|r| r.response.rect.height()).unwrap_or(0.0));
            });
            out.textures_delta.clear();
        }
        let last = heights[heights.len() - 1];
        assert!((last - heights[5]).abs() < 0.5, "window grew: {:?}", &heights[..]);
    }
}
