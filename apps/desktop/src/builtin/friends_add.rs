//! "Add a friend" on the page of the friends: by friend code, by the address of a
//! profile, by a link that invites, or by a search for the name. The Steam
//! interface has the look of Steam's own page, whose sizes come from its files.

use crate::steam::web_style as web;
use client::friends_add::{Who, who};
use client::{Command, Event};
use egui::{Align, Color32, Margin, Rect, Sense, Shadow, Stroke, Ui, Vec2, pos2, vec2};
use extensions::Ctx;
use i18n::t;
use model::{FoundUser, FriendInvite, PeopleSearch, Relationship, SteamId, art};
use ui::steam_style::{self as s, hex};
use ui::widgets::{self as w, EditMenu};
use ui::Theme;
use std::collections::HashMap;

/// How long typing pauses before Steam is asked who that is.
const PAUSE: f64 = 0.5;
/// How many people Steam puts on a page of its search.
const ON_PAGE: u32 = 20;

#[derive(Default)]
pub struct AddFriend {
    /// The account all this belongs to.
    me: SteamId,
    /// What is in the field for codes and addresses, and when it last changed.
    text: String,
    since: f64,
    asked: Option<Who>,
    found: Option<(Who, Result<Option<FoundUser>, String>)>,
    /// Who was invited from the card that is on screen.
    invited: Option<SteamId>,
    /// The link of somebody else was used, and what Steam said.
    used: Option<Result<(), String>>,
    /// The link of this account. The first `None`: Steam was not asked.
    link: Option<Result<Option<FriendInvite>, String>>,
    waits_for_link: bool,
    /// What was copied last, and when.
    copied: Option<(Copied, f64)>,
    name: String,
    /// The search whose answer is awaited.
    searching: Option<(String, u32)>,
    people: Option<Result<PeopleSearch, String>>,
    /// Who was invited from the list, and how they stood to this account then: until
    /// Steam says that this changed, they are not invited again.
    pending: HashMap<SteamId, Relationship>,
}

#[derive(Clone, Copy, PartialEq)]
enum Copied {
    Code,
    Link,
}

impl AddFriend {
    /// Shows whom a code, an address or a link leads to. Nothing is sent to them.
    pub fn look_at(&mut self, text: &str) {
        *self = Self { me: self.me, text: text.to_owned(), link: self.link.take(), waits_for_link: self.waits_for_link, ..Default::default() };
    }

    pub fn on_event(&mut self, event: &Event) {
        match event {
            Event::LoggedOut { .. } => *self = Self::default(),
            // What was asked for before the sign-in stays.
            Event::LoggedIn { steam_id, .. } if self.me == 0 => self.me = *steam_id,
            Event::LoggedIn { steam_id, .. } if self.me != *steam_id => *self = Self { me: *steam_id, ..Default::default() },
            Event::ProfileFound { who, result } if self.asked.as_ref() == Some(who) => self.found = Some((who.clone(), result.clone())),
            Event::PeopleFound { text, page, result } if self.searching.as_ref() == Some(&(text.clone(), *page)) => {
                self.searching = None;
                self.people = Some(result.clone());
            }
            Event::FriendInvite(result) => {
                self.waits_for_link = false;
                // An error must not hide a link that still works.
                if result.is_ok() || !matches!(self.link, Some(Ok(Some(_)))) {
                    self.link = Some(result.clone());
                }
            }
            // The button can be pressed again. The app says why.
            Event::FriendRequestRefused => {
                self.invited = None;
                self.pending.clear();
            }
            Event::FriendInviteRedeemed { steam_id, result } if self.invited == Some(*steam_id) => self.used = Some(result.clone()),
            _ => {}
        }
    }

    pub fn page(&mut self, ui: &mut Ui, t: &Theme, ctx: &mut Ctx) {
        ui.set_max_width(ui.available_width().min(940.0));
        ui.spacing_mut().item_spacing.y = 0.0;
        if self.people.is_some() || self.searching.is_some() {
            return self.results(ui, t, ctx);
        }
        // Only a look at the links that are there. A new one is made by a click.
        if self.link.is_none() && !self.waits_for_link && ctx.state.online() {
            self.waits_for_link = true;
            ctx.send(Command::LoadFriendInvite { create: false });
        }
        title(ui, t, t!("Add a friend|page"));
        section(ui, t, 102, |ui| self.by_code(ui, t, ctx));
        section(ui, t, 51, |ui| self.by_link(ui, t, ctx));
        section(ui, t, 102, |ui| {
            heading(ui, t, t!("Or look somebody up by name"));
            ui.add_space(2.0);
            self.name_field(ui, t, ctx);
        });
    }

    /// One's own code, and the field for the code or address of somebody else.
    fn by_code(&mut self, ui: &mut Ui, t: &Theme, ctx: &mut Ctx) {
        heading(ui, t, t!("Your Friend Code"));
        ui.add_space(8.0);
        let code = model::steam_id_to_account(ctx.state.steam_id).to_string();
        self.copy_row(ui, t, Copied::Code, &code, 32.0);
        ui.add_space(-10.0);
        paragraph(ui, t, t!("To send somebody an invite, type their Friend Code here."));
        ui.add_space(-5.0);
        paragraph(ui, t, t!("The address of their profile or a link that invites you works too."));
        let now = ui.input(|i| i.time);
        let field = text_field(ui, t, "friend-code", &mut self.text, t!("Enter a Friend Code"));
        if field.changed() {
            self.since = now;
            (self.asked, self.found, self.invited, self.used) = (None, None, None, None);
        }
        let meant = who(&self.text);
        if let Some(meant) = meant.as_ref().filter(|meant| self.asked.as_ref() != Some(meant)) {
            let waited = now - self.since;
            if waited < PAUSE && field.has_focus() && !ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                ui.ctx().request_repaint_after(std::time::Duration::from_secs_f64(PAUSE - waited + 0.02));
            } else {
                self.asked = Some(meant.clone());
                ctx.send(Command::FindProfile { who: meant.clone() });
            }
        }
        if meant.is_none() {
            if !self.text.trim().is_empty() && now - self.since > PAUSE {
                note(ui, t, t!("Enter a friend code (numbers) or a link like steamcommunity.com/profiles/7656…"), Note::Wrong);
            }
            return;
        }
        match self.found.clone().filter(|(who, _)| Some(who) == meant.as_ref()) {
            None => {
                ui.add_space(12.0);
                ui.add(egui::Spinner::new().size(18.0));
            }
            Some((_, Err(why))) => note(ui, t, &i18n::tr_dyn(&why), Note::Wrong),
            Some((Who::Named(_), Ok(None))) => note(ui, t, t!("No Steam profile at that address"), Note::Wrong),
            Some((_, Ok(None))) => note(ui, t, t!("No profile was found for this code. It may be mistyped."), Note::Wrong),
            Some((who, Ok(Some(user)))) => self.person(ui, t, ctx, &who, &user),
        }
    }

    /// The card of the person that a code or an address leads to.
    fn person(&mut self, ui: &mut Ui, t: &Theme, ctx: &mut Ctx, who: &Who, user: &FoundUser) {
        ui.add_space(10.0);
        let steam = ui::steam(t);
        let relation = relation(ctx.state, user.steam_id);
        let me = user.steam_id == ctx.state.steam_id;
        let friend = relation == Relationship::Friend;
        let stands = standing(ctx.state, user.steam_id);
        let frame = if steam {
            egui::Frame::new().fill(hex(0x2c3842)).corner_radius(4).inner_margin(15).shadow(Shadow { offset: [0, 4], blur: 20, spread: 0, color: Color32::from_black_alpha(64) })
        } else {
            egui::Frame::new().fill(t.surface).corner_radius(t.corner_small()).inner_margin(15)
        };
        frame.show(ui, |ui| {
            ui.set_width(ui.available_width().min(560.0));
            let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 80.0), Sense::hover());
            let face = Rect::from_min_size(row.min, Vec2::splat(80.0));
            picture(ui, t, face, &user.avatar);
            let label = match who {
                Who::Invite(..) => t!("Add Friend"),
                _ if relation == Relationship::RequestRecipient => t!("Accept"),
                _ => t!("Send Invite"),
            };
            let open = stands.is_none() && self.invited != Some(user.steam_id) && ctx.state.online();
            let wide = button_width(ui, t, label);
            let place = Rect::from_center_size(pos2(row.right() - wide / 2.0, row.center().y), vec2(wide, 32.0));
            let room = place.left() - face.right() - 32.0;
            let left = face.right() + 20.0;
            let (bright, dim) = if steam { (hex(0xf5f5f5), web::GREY) } else { (t.text, t.text_dim) };
            let name = s::cut(ui.painter(), &user.name, w::font(17.0), bright, room);
            s::galley(ui.painter(), pos2(left, row.top() + 14.0), Align::Min, name, bright);
            let profile = web::link_at(ui, "profile", pos2(left, row.top() + 35.0), t!("Profile Link"), w::font(14.0), if steam { hex(0x09b9ff) } else { t.accent });
            if profile.clicked() {
                ctx.navigate("profile", Some(user.steam_id.to_string()));
            }
            for (n, line) in user.details.lines().take(2).enumerate() {
                let line = s::cut(ui.painter(), line, w::font(14.0), dim, room);
                s::galley(ui.painter(), pos2(left, row.top() + 53.0 + 18.0 * n as f32), Align::Min, line, dim);
            }
            if button_at(ui, t, "invite", place, label, open, true) {
                self.invited = Some(user.steam_id);
                self.used = None;
                match who {
                    Who::Invite(_, token) => ctx.send(Command::RedeemFriendInvite { steam_id: user.steam_id, token: token.clone() }),
                    _ => ctx.send(Command::AddFriend { steam_id: user.steam_id }),
                }
            }
            let invites = matches!(who, Who::Invite(..));
            let failed = matches!(self.used, Some(Err(_)));
            if me {
                note(ui, t, if invites { t!("This invite is valid, but it comes from your own account.") } else { t!("This is your own profile.") }, Note::Plain);
            } else if invites && self.used == Some(Ok(())) {
                note(ui, t, &t!("You and {name} are friends now.", name = user.name), Note::Right);
            } else if failed {
                note(ui, t, t!("This invite could not be accepted."), Note::Wrong);
                self.invited = None;
            } else if friend {
                note(ui, t, t!("This user is on your Friends List already"), Note::Plain);
            } else if self.invited == Some(user.steam_id) && !invites && relation == Relationship::RequestInitiator {
                note(ui, t, &t!("Invite successfully sent to {name}!", name = user.name), Note::Right);
            } else if let Some(stands) = stands {
                note(ui, t, stands, Note::Plain);
            }
        });
    }

    /// The link that invites others.
    fn by_link(&mut self, ui: &mut Ui, t: &Theme, ctx: &mut Ctx) {
        heading(ui, t, t!("Or send a Quick Invite"));
        ui.add_space(-7.0);
        paragraph(ui, t, t!("Create a link and send it by email or SMS. Anyone who accepts it becomes your friend right away. Take care when you post it where everyone can see it."));
        paragraph(ui, t, t!("NOTE: A link works once, for one person, and stops working after 30 days."));
        ui.add_space(10.0);
        match self.link.clone() {
            Some(Ok(Some(invite))) => self.copy_row(ui, t, Copied::Link, &invite.link, 14.0),
            Some(Err(_)) => {
                note(ui, t, t!("Failed to load invite links!"), Note::Wrong);
                ui.add_space(10.0);
            }
            _ => {}
        }
        let label = t!("Generate new link");
        let (row, _) = ui.allocate_exact_size(vec2(button_width(ui, t, label), 32.0), Sense::hover());
        if button_at(ui, t, "new-link", row, label, !self.waits_for_link && ctx.state.online(), false) {
            self.waits_for_link = true;
            ctx.send(Command::LoadFriendInvite { create: true });
        }
    }

    /// A code or a link in large letters, with the button that copies it.
    fn copy_row(&mut self, ui: &mut Ui, t: &Theme, what: Copied, text: &str, size: f32) {
        let steam = ui::steam(t);
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width().min(620.0), if what == Copied::Code { 58.0 } else { 46.0 }), Sense::hover());
        ui.add_space(15.0);
        let (ground, bright) = if steam { (Color32::from_rgba_unmultiplied(0x90, 0x90, 0x90, 0x1a), hex(0xf5f5f5)) } else { (t.surface, t.text) };
        ui.painter().rect_filled(rect, 4, ground);
        let now = ui.input(|i| i.time);
        let copied = self.copied.is_some_and(|(last, at)| last == what && now - at < 1.0);
        let label = if copied { t!("Copied") } else { t!("Copy") };
        let label = if steam { label.to_uppercase() } else { label.to_owned() };
        let wide = ui.painter().layout_no_wrap(label.clone(), w::font(14.0), bright).size().x + if rect.width() < 420.0 { 28.0 } else { 80.0 };
        let place = Rect::from_min_max(pos2(rect.right() - 7.0 - wide, rect.top() + 7.0), rect.max - Vec2::splat(7.0));
        let words = s::cut(ui.painter(), text, w::font(size), bright, place.left() - rect.left() - 28.0);
        s::galley(ui.painter(), pos2(rect.left() + 14.0, rect.center().y), Align::Min, words, bright);
        let resp = web::spot(ui, ("copy", what as u8), place, &label);
        let k = web::over(ui, &resp);
        let rest = if steam { Color32::from_rgba_unmultiplied(0x90, 0x90, 0x90, 0x33) } else { t.raised };
        ui.painter().rect_filled(place, 3, w::mix(rest, if steam { hex(0x5a6a78) } else { t.surface_hover }, k));
        s::line(ui.painter(), place.center(), Align::Center, &label, w::font(14.0), bright);
        if resp.clicked() {
            ui.ctx().copy_text(text.to_owned());
            self.copied = Some((what, now));
            ui.ctx().request_repaint_after(std::time::Duration::from_secs(1));
        }
    }

    // ---------- by name ----------

    fn name_field(&mut self, ui: &mut Ui, t: &Theme, ctx: &mut Ctx) {
        let field = text_field(ui, t, "friend-name", &mut self.name, t!("The name on your friend's profile"));
        let sign = Rect::from_center_size(pos2(field.rect.right() - 21.0, field.rect.center().y), Vec2::splat(30.0));
        let look = web::spot(ui, "search", sign, t!("Search"));
        let color = w::mix(if ui::steam(t) { web::GREY } else { t.text_dim }, Color32::WHITE, web::over(ui, &look));
        crate::steam::glyphs::paint(ui, sign.shrink(6.0), crate::steam::glyphs::SEARCH, color);
        let entered = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        if entered || look.clicked() {
            self.search(ctx, 1);
        }
    }

    fn search(&mut self, ctx: &mut Ctx, page: u32) {
        let text = self.name.trim().to_owned();
        // An address in the wrong field leads to its person all the same.
        if text.contains('/') && who(&text).is_some() {
            return self.look_at(&text);
        }
        if !text.is_empty() && ctx.state.online() {
            self.searching = Some((text.clone(), page));
            ctx.send(Command::SearchPeople { text, page, language: i18n::language().steam_name().into() });
        }
    }

    /// Steam's page with the people whose name fits.
    fn results(&mut self, ui: &mut Ui, t: &Theme, ctx: &mut Ctx) {
        let steam = ui::steam(t);
        let (bright, dim) = if steam { (Color32::WHITE, web::GREY) } else { (t.text, t.text_dim) };
        if web::link(ui, t!("« Back|report"), w::font(14.0), if steam { web::LINK } else { t.accent }).clicked() {
            (self.people, self.searching) = (None, None);
            return;
        }
        ui.vertical_centered(|ui| {
            ui.label(egui::RichText::new(t!("Search for friends")).font(s::font_light(28.0)).color(bright));
            ui.label(w::text(t!("Search the Steam Community by alias."), 14.0, dim));
        });
        ui.add_space(12.0);
        self.name_field(ui, t, ctx);
        ui.add_space(24.0);
        let waits = self.searching.is_some();
        let people = match self.people.clone() {
            Some(Ok(people)) => people,
            Some(Err(why)) if !waits => return note(ui, t, &i18n::tr_dyn(&why), Note::Wrong),
            _ => {
                ui.vertical_centered(|ui| ui.add(egui::Spinner::new().size(28.0)));
                return;
            }
        };
        let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::hover());
        let heading = s::capitals(ui.painter(), t!("Individuals|search"), w::font(17.0), 2.0, bright);
        s::galley(ui.painter(), pos2(row.left(), row.center().y), Align::Min, heading, bright);
        let last = people.total.div_ceil(ON_PAGE);
        let mut right = row.right();
        let mut turn = None;
        for (label, page, there) in [(">", people.page + 1, people.page < last), ("<", people.page.saturating_sub(1), people.page > 1)] {
            if there {
                let place = Rect::from_min_size(pos2(right - 28.0, row.center().y - 12.0), vec2(28.0, 24.0));
                if web::button_at(ui, ("page", label), place, label, web::Look::Tint).clicked() && !waits {
                    turn = Some(page);
                }
                right = place.left() - 6.0;
            }
        }
        if people.total > 0 {
            let first = (people.page - 1) * ON_PAGE + 1;
            let end = (first + ON_PAGE - 1).min(people.total);
            let words = t!("Showing {a} - {b} of {n}|search", a = first, b = end, n = web::count(people.total.into()));
            s::line(ui.painter(), pos2(right - 4.0, row.center().y), Align::Max, &words, w::font(13.0), dim);
        }
        if let Some(page) = turn {
            self.name = people.text.clone();
            self.search(ctx, page);
        }
        if people.people.is_empty() {
            ui.add_space(20.0);
            ui.vertical_centered(|ui| ui.label(egui::RichText::new(t!("No one found with that name.")).font(s::font_light(22.0)).color(dim)));
        }
        self.pending.retain(|id, was| relation(ctx.state, *id) == *was);
        ui.add_enabled_ui(!waits, |ui| people.people.iter().for_each(|user| self.row(ui, t, ctx, user)));
    }

    /// One person that the search found.
    fn row(&mut self, ui: &mut Ui, t: &Theme, ctx: &mut Ctx, user: &FoundUser) {
        let steam = ui::steam(t);
        let ground = if steam { Color32::from_black_alpha(102) } else { t.raised };
        let (link, dim) = if steam { (web::LINK, web::GREY) } else { (t.accent, t.text_dim) };
        ui.push_id(user.steam_id, |ui| {
            egui::Frame::new().fill(ground).inner_margin(Margin { left: 10, right: 18, top: 12, bottom: 12 }).show(ui, |ui| {
                ui.set_width(ui.available_width());
                let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 64.0), Sense::hover());
                let face = Rect::from_min_size(row.min, Vec2::splat(64.0));
                picture(ui, t, face, &user.avatar);
                let relation = relation(ctx.state, user.steam_id);
                let state = standing(ctx.state, user.steam_id);
                let label = if relation == Relationship::RequestRecipient { t!("Accept") } else { t!("Add as friend") };
                let wide = state.map_or_else(|| button_width(ui, t, label), |state| ui.painter().layout_no_wrap(state.to_owned(), w::font(13.0), dim).size().x);
                let place = Rect::from_center_size(pos2(row.right() - wide / 2.0, row.center().y), vec2(wide, 30.0));
                if let Some(state) = state {
                    s::line(ui.painter(), place.center(), Align::Center, state, w::font(13.0), dim);
                } else if button_at(ui, t, "add", place, label, ctx.state.online() && !self.pending.contains_key(&user.steam_id), true) {
                    self.pending.insert(user.steam_id, relation);
                    ctx.send(Command::AddFriend { steam_id: user.steam_id });
                }
                let left = face.right() + 12.0;
                let room = place.left() - left - 12.0;
                let name = s::cut(ui.painter(), &user.name, w::font(15.0), Color32::PLACEHOLDER, room);
                let resp = web::spot(ui, "name", Rect::from_min_size(pos2(left, row.top()), vec2(name.size().x, 22.0)), &user.name);
                s::galley(ui.painter(), pos2(left, row.top() + 11.0), Align::Min, name, w::mix(link, if steam { Color32::WHITE } else { t.text }, web::over(ui, &resp)));
                if resp.clicked() || web::spot(ui, "face", face, &user.name).clicked() {
                    ctx.navigate("profile", Some(user.steam_id.to_string()));
                }
                for (n, line) in user.details.lines().take(2).enumerate() {
                    let line = s::cut(ui.painter(), line, w::font(13.0), dim, room);
                    s::galley(ui.painter(), pos2(left, row.top() + 31.0 + 18.0 * n as f32), Align::Min, line, dim);
                }
                if !user.matched.is_empty() {
                    ui.add_space(6.0);
                    egui::Frame::new().fill(if steam { Color32::from_white_alpha(26) } else { t.surface }).inner_margin(Margin { left: 10, right: 18, top: 12, bottom: 12 }).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.add(egui::Label::new(w::text(&user.matched, 12.0, dim)).wrap());
                    });
                }
            });
        });
        ui.add_space(10.0);
    }
}

fn relation(state: &client::State, id: SteamId) -> Relationship {
    state.friends.get(&id).copied().unwrap_or(Relationship::None)
}

/// Why somebody cannot be invited, `None` for those who can.
fn standing(state: &client::State, id: SteamId) -> Option<&'static str> {
    match relation(state, id) {
        _ if id == state.steam_id => Some(t!("That's you")),
        Relationship::Friend => Some(t!("Friends|search")),
        Relationship::RequestInitiator => Some(t!("Invite sent")),
        Relationship::Blocked | Relationship::Ignored => Some(t!("Blocked|search")),
        _ => None,
    }
}

// ---------- the parts, in Steam's look or that of the theme ----------

fn title(ui: &mut Ui, t: &Theme, text: &str) {
    if !ui::steam(t) {
        ui.label(w::text_bold(text, 20.0, t.text));
        ui.add_space(10.0);
        return;
    }
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 36.0), Sense::hover());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, text));
    ui.painter().rect_filled(rect, web::SQUARE, hex(0x015e80));
    let words = s::capitals(ui.painter(), text, w::font(14.0), 0.42, Color32::WHITE);
    s::galley(ui.painter(), pos2(rect.left() + 20.0, rect.center().y), Align::Min, words, Color32::WHITE);
}

/// A part of the page. `dark`: how black its ground is in Steam's look.
fn section(ui: &mut Ui, t: &Theme, dark: u8, add: impl FnOnce(&mut Ui)) {
    let steam = ui::steam(t);
    let frame = if steam { egui::Frame::new().fill(Color32::from_black_alpha(dark)).inner_margin(20) } else { w::panel(t) };
    frame.show(ui, |ui| {
        ui.set_width(ui.available_width());
        add(ui);
    });
    if !steam {
        ui.add_space(12.0);
    }
}

fn heading(ui: &mut Ui, t: &Theme, text: &str) {
    let color = if ui::steam(t) { hex(0xf5f5f5) } else { t.text };
    web::paragraph(ui, text, w::font(17.0), 20.0, color, 0);
}

fn paragraph(ui: &mut Ui, t: &Theme, text: &str) {
    ui.add_space(10.0);
    let color = if ui::steam(t) { web::GREY } else { t.text_dim };
    ui.scope(|ui| {
        ui.set_max_width(620.0);
        web::paragraph(ui, text, w::font(14.0), 18.0, color, 0);
    });
    ui.add_space(5.0);
}

#[derive(Clone, Copy)]
enum Note {
    Plain,
    Right,
    Wrong,
}

fn note(ui: &mut Ui, t: &Theme, text: &str, kind: Note) {
    ui.add_space(10.0);
    let color = match (kind, ui::steam(t)) {
        (Note::Plain, true) => Color32::WHITE,
        (Note::Right, true) => hex(0x95d83b),
        (Note::Wrong, true) => hex(0xc44848),
        (Note::Plain, false) => t.text_dim,
        (Note::Right, false) => t.online,
        (Note::Wrong, false) => t.away,
    };
    web::paragraph(ui, text, w::font(14.0), 20.0, color, 0);
}

fn text_field(ui: &mut Ui, t: &Theme, id: &str, value: &mut String, hint: &str) -> egui::Response {
    ui.add_space(10.0);
    let wide = ui.available_width().min(598.0);
    if ui::steam(t) {
        return s::input(ui, value, hint, wide, false).with_edit_menu();
    }
    let edit = egui::TextEdit::singleline(value).id(ui.scope_id().with(id)).hint_text(hint).background_color(t.surface).desired_width(wide - 20.0).margin(vec2(10.0, 8.0));
    ui.add(edit).with_edit_menu()
}

fn picture(ui: &Ui, t: &Theme, rect: Rect, url: &str) {
    let url = if url.is_empty() { art::avatar(None) } else { url.to_owned() };
    w::image_or_skeleton(ui, t, rect, &url, egui::CornerRadius::same(2));
}

fn button_width(ui: &Ui, _t: &Theme, label: &str) -> f32 {
    (ui.painter().layout_no_wrap(label.to_owned(), w::font(14.0), Color32::PLACEHOLDER).size().x + 40.0).ceil()
}

/// A button over `rect`. True when it was clicked.
fn button_at(ui: &Ui, t: &Theme, id: &str, rect: Rect, label: &str, enabled: bool, main: bool) -> bool {
    let steam = ui::steam(t);
    let resp = web::spot(ui, id, rect, label);
    let k = if enabled { web::over(ui, &resp) } else { 0.0 };
    let dim = |c: Color32| if enabled { c } else { c.gamma_multiply(0.45) };
    let ink = match (steam, main) {
        (true, true) => {
            let (a, b) = (w::mix(hex(0x47bfff), hex(0x6acbff), k), w::mix(hex(0x1a44c2), hex(0x3a64e2), k));
            w::gradient_rounded(ui.painter(), rect, dim(a), dim(b), true, egui::CornerRadius::same(2));
            Color32::WHITE
        }
        (true, false) => {
            ui.painter().rect_filled(rect, 2, dim(w::mix(hex(0x3d4450), hex(0x464d58), k)));
            s::TEXT
        }
        (false, true) => {
            ui.painter().rect_filled(rect, t.corner_small(), dim(w::mix(t.accent, Color32::WHITE, 0.15 * k)));
            t.on_accent
        }
        (false, false) => {
            ui.painter().rect_filled(rect, t.corner_small(), dim(w::mix(t.surface, t.surface_hover, k)));
            ui.painter().rect_stroke(rect, t.corner_small(), Stroke::new(1.0, t.border), egui::StrokeKind::Inside);
            t.text
        }
    };
    s::line(ui.painter(), rect.center(), Align::Center, label, w::font(14.0), dim(ink));
    enabled && resp.clicked()
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Event as Input, Key, PointerButton, Pos2, RawInput};

    const ME: SteamId = model::account_to_steam_id(5);
    const ADA: SteamId = model::account_to_steam_id(4_275_878_552);

    struct Bench {
        egui: egui::Context,
        theme: Theme,
        state: client::State,
        page: AddFriend,
        client: client::Client,
        sent: tokio::sync::mpsc::UnboundedReceiver<Command>,
        time: f64,
    }

    impl Bench {
        fn new(theme: Theme) -> Self {
            let (send, sent) = tokio::sync::mpsc::unbounded_channel();
            let state = client::State { steam_id: ME, link: client::Link::Online, ..Default::default() };
            Self { egui: Default::default(), theme, state, page: Default::default(), client: client::Client::from_sender(send), sent, time: 0.0 }
        }

        fn frame(&mut self, events: Vec<Input>) -> Vec<(String, Rect)> {
            self.time += 0.1;
            let input = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1000.0, 2400.0))), time: Some(self.time), events, ..Default::default() };
            let local = local::LocalState::default();
            let (mut registry, mut actions) = (extensions::Registry::default(), Vec::new());
            let (page, state, theme, client) = (&mut self.page, &self.state, &self.theme, &self.client);
            let mut out = self.egui.clone().run_ui(input, |ui| page.page(ui, theme, &mut Ctx::new(state, &local, theme, 1.0, client, &mut registry, &mut actions)));
            out.textures_delta.clear();
            let text = |s: &egui::epaint::ClippedShape| if let egui::Shape::Text(t) = &s.shape { Some((t.galley.text().to_owned(), t.visual_bounding_rect())) } else { None };
            out.shapes.iter().filter_map(text).collect()
        }

        fn click(&mut self, label: &str) {
            self.frame(vec![]);
            let texts = self.frame(vec![]);
            let at = texts.iter().find(|(text, _)| text == label).unwrap_or_else(|| panic!("{label}: {texts:?}")).1.center();
            let button = |pressed| Input::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Default::default() };
            for events in [vec![Input::PointerMoved(at)], vec![button(true)], vec![button(false)]] {
                self.frame(events);
            }
        }

        /// Writes into a field and waits longer than Steam's pause.
        fn write(&mut self, hint: &str, text: &str) {
            self.click(hint);
            self.frame(vec![Input::Text(text.into())]);
            (0..7).for_each(|_| _ = self.frame(vec![]));
        }

        fn sent(&mut self) -> Vec<Command> {
            std::iter::from_fn(|| self.sent.try_recv().ok()).collect()
        }

        fn sees(&mut self, text: &str) -> bool {
            self.frame(vec![]).iter().any(|(seen, _)| seen == text)
        }
    }

    fn themes() -> [Theme; 2] {
        [Theme::default(), Theme { widget_style: ui::WidgetStyle::Steam, ..Theme::default() }]
    }

    fn ada() -> FoundUser {
        FoundUser { steam_id: ADA, name: "Ada".into(), ..Default::default() }
    }

    #[test]
    fn somebody_is_invited_after_their_profile_was_shown() {
        for theme in themes() {
            let mut b = Bench::new(theme);
            b.frame(vec![]);
            assert!(matches!(b.sent()[..], [Command::LoadFriendInvite { create: false }]), "no link is made by opening the page");
            b.write("Enter a Friend Code", "https://steamcommunity.com/id/ada/");
            let sent = b.sent();
            let [Command::FindProfile { who }] = &sent[..] else { panic!("{sent:?}") };
            assert_eq!(*who, Who::Named("ada".into()));
            b.page.on_event(&Event::ProfileFound { who: who.clone(), result: Ok(Some(ada())) });
            assert!(b.sees("Ada") && b.sent().is_empty());
            b.click("Send Invite");
            assert!(matches!(b.sent()[..], [Command::AddFriend { steam_id: ADA }]));
            b.click("Send Invite");
            assert!(b.sent().is_empty(), "not twice");
            b.page.on_event(&Event::FriendRequestRefused);
            b.click("Send Invite");
            assert!(matches!(b.sent()[..], [Command::AddFriend { steam_id: ADA }]), "again after a refusal");
            b.state.friends.insert(ADA, Relationship::RequestInitiator);
            assert!(b.sees("Invite successfully sent to Ada!"));
        }
    }

    #[test]
    fn a_link_of_somebody_is_used_by_a_click_only() {
        for theme in themes() {
            let mut b = Bench::new(theme);
            b.page.look_at("https://s.team/p/wvtr-qpnm/hjkmnpqr");
            (0..8).for_each(|_| _ = b.frame(vec![]));
            let who = Who::Invite(ADA, "hjkmnpqr".into());
            let sent = b.sent();
            assert!(sent.iter().any(|c| matches!(c, Command::FindProfile { who: asked } if *asked == who)));
            assert!(!sent.iter().any(|c| matches!(c, Command::RedeemFriendInvite { .. })));
            b.page.on_event(&Event::ProfileFound { who, result: Ok(Some(ada())) });
            b.click("Add Friend");
            let sent = b.sent();
            assert!(matches!(&sent[..], [Command::RedeemFriendInvite { steam_id: ADA, token }] if token == "hjkmnpqr"), "{sent:?}");
            b.page.on_event(&Event::FriendInviteRedeemed { steam_id: ADA, result: Ok(()) });
            assert!(b.sees("You and Ada are friends now."));
        }
    }

    #[test]
    fn oneself_and_friends_cannot_be_invited() {
        for (id, relation, said) in [(ME, None, "This is your own profile."), (ADA, Some(Relationship::Friend), "This user is on your Friends List already"), (ADA, Some(Relationship::Blocked), "Blocked"), (ADA, Some(Relationship::RequestInitiator), "Invite sent")] {
            let mut b = Bench::new(Theme::default());
            b.state.friends.extend(relation.map(|r| (id, r)));
            b.page.look_at(&id.to_string());
            (0..8).for_each(|_| _ = b.frame(vec![]));
            b.page.on_event(&Event::ProfileFound { who: Who::Player(id), result: Ok(Some(FoundUser { steam_id: id, name: "Somebody".into(), ..Default::default() })) });
            assert!(b.sees(said));
            b.sent();
            b.click("Send Invite");
            assert!(b.sent().is_empty());
        }
    }

    #[test]
    fn a_code_without_a_profile_may_be_mistyped() {
        for (text, said) in [("4275878552", "No profile was found for this code. It may be mistyped."), ("steamcommunity.com/id/ada", "No Steam profile at that address")] {
            let mut b = Bench::new(Theme::default());
            b.page.look_at(text);
            (0..8).for_each(|_| _ = b.frame(vec![]));
            b.page.on_event(&Event::ProfileFound { who: who(text).unwrap(), result: Ok(None) });
            assert!(b.sees(said), "{text}");
        }
    }

    #[test]
    fn a_new_link_is_made_by_a_click() {
        let mut b = Bench::new(Theme::default());
        b.page.look_at("https://s.team/p/wvtr-qpnm/hjkmnpqr");
        b.page.on_event(&Event::LoggedIn { steam_id: ME, account: "me".into() });
        assert_eq!(b.page.text, "https://s.team/p/wvtr-qpnm/hjkmnpqr", "a link that was opened before the sign-in stays");
        b.page.look_at("");
        b.frame(vec![]);
        b.page.on_event(&Event::FriendInvite(Ok(None)));
        b.sent();
        b.click("Generate new link");
        assert!(matches!(b.sent()[..], [Command::LoadFriendInvite { create: true }]));
        b.page.on_event(&Event::FriendInvite(Ok(Some(FriendInvite { link: "https://s.team/p/f/new".into(), expires: 9 }))));
        assert!(b.sees("https://s.team/p/f/new"));
        // A failure later does not hide it.
        b.page.on_event(&Event::FriendInvite(Err("busy".into())));
        assert!(b.sees("https://s.team/p/f/new"));
        // Another account must not hand it out.
        b.page.on_event(&Event::LoggedIn { steam_id: ADA, account: "ada".into() });
        assert!(!b.sees("https://s.team/p/f/new"));
    }

    #[test]
    fn an_address_in_the_field_for_names_is_looked_up() {
        let mut b = Bench::new(Theme::default());
        b.write("The name on your friend's profile", "steamcommunity.com/id/ada");
        b.sent();
        b.frame(vec![Input::Key { key: Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() }]);
        (0..8).for_each(|_| _ = b.frame(vec![]));
        assert!(matches!(&b.sent()[..], [Command::FindProfile { who: Who::Named(name) }] if name == "ada"));
    }

    #[test]
    fn a_search_shows_people_page_by_page() {
        for theme in themes() {
            let mut b = Bench::new(theme);
            b.write("The name on your friend's profile", "ada");
            b.sent();
            b.frame(vec![Input::Key { key: Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() }]);
            assert!(matches!(&b.sent()[..], [Command::SearchPeople { text, page: 1, .. }] if text == "ada"));
            let answer = |page, total| Event::PeopleFound { text: "ada".into(), page, result: Ok(PeopleSearch { text: "ada".into(), page, total, people: vec![ada()] }) };
            b.page.on_event(&answer(1, 21));
            assert!(b.sees("Showing 1 - 20 of 21"));
            b.click("Add as friend");
            assert!(matches!(b.sent()[..], [Command::AddFriend { steam_id: ADA }]));
            b.click("Add as friend");
            assert!(b.sent().is_empty(), "not twice before Steam's answer");
            b.state.friends.insert(ADA, Relationship::RequestInitiator);
            assert!(b.sees("Invite sent"));
            // She said no, and can be asked again.
            b.state.friends.remove(&ADA);
            b.click("Add as friend");
            b.page.on_event(&Event::FriendRequestRefused);
            b.click("Add as friend");
            assert_eq!(b.sent().len(), 2);
            b.click(">");
            assert!(matches!(b.sent()[..], [Command::SearchPeople { page: 2, .. }]));
            b.page.on_event(&answer(2, 21));
            assert!(b.sees("Showing 21 - 21 of 21"));
            // An answer to an older search does not come back.
            b.page.on_event(&answer(1, 99));
            assert!(b.sees("Showing 21 - 21 of 21"));
            b.click("« Back");
            assert!(b.sees("Generate new link"));
        }
    }
}
