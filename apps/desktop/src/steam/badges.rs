//! Badges in the Steam interface: a child module of `builtin::profile::pages`.
//! The list of a profile, the cards of a game with what is missing, and the box
//! in which cards become a badge. One click sends one request.

use super::super::{level_badge, open_badge};
use super::*;
use crate::steam::{web_parts, web_style as web};
use client::once::Miss;
use egui::{Shape, Stroke, StrokeKind, Vec2};
use model::{AppId, Badge, BadgeOrder, Card, CardBadge, CardSet, Crafted};
use ui::steam_style::{self as s, hex};

const WIDE: f32 = 948.0;
const EDGE: Color32 = hex(0x2d2b2b);
const BLUE: Color32 = hex(0x5491cf);
const TEXT: Color32 = web::GREY;
const DEAD: Color32 = hex(0x646464);
/// A card, and from one to the next.
const CARD: Vec2 = Vec2::new(225.0, 261.0);
const STEP: Vec2 = Vec2::new(233.0, 315.0);
/// The request gives up after 20 seconds. This is for a connection that went away with it.
const LONGEST: f64 = 40.0;
/// How long the cards of a set take to come in, one after the other, and how
/// long each of them turns.
const COME: f32 = 4.0;
const TURN: f32 = 4.0;

/// The badge that is being made.
pub(crate) struct Crafting {
    app: AppId,
    foil: bool,
    since: f64,
    /// The cards that turn in the box.
    pictures: Vec<String>,
    done: Option<Result<Crafted, Miss>>,
}

/// What these pages remember between frames.
#[derive(Default)]
pub(crate) struct State {
    crafting: Option<Crafting>,
    /// The set that was asked for since its page was opened, and whether the answer
    /// is there. Nothing is crafted from an older page: its cards may be gone.
    set: Option<(CardsOf, bool)>,
    /// The part of a list that is wanted when it isn't its first page as Steam
    /// sorts it, which `client::State` has, and what came of it.
    wanted: Option<(SteamId, BadgeOrder, u32)>,
    list: Option<(SteamId, model::Badges)>,
}

/// The cards of a game on a profile. `true`: the foil set.
type CardsOf = (SteamId, AppId, bool);

impl State {
    /// A page of the profile was opened: its cards can be others by now.
    pub(crate) fn opened(&mut self) {
        self.set = None;
    }
}

impl Profile {
    /// The badges of a profile, or the cards of one of them. `false`: another
    /// theme or another list.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn steam_badges(&mut self, ui: &mut Ui, t: &Theme, ctx: &mut Ctx, id: SteamId, name: &str, mine: bool, section: Section) -> bool {
        if !ui::steam(t) || !matches!(section, Section::Badges | Section::Cards) {
            return false;
        }
        ui.spacing_mut().item_spacing = Vec2::ZERO;
        // These pages have no light behind them.
        ui.painter().rect_filled(ui.clip_rect(), CornerRadius::ZERO, web::GROUND);
        let top = ui.cursor().top();
        let app = self.cards.0;
        let game = (section == Section::Cards).then(|| {
            // Steam's page names a game that isn't in the library.
            let read = || ctx.state.card_sets.get(&(id, app, self.cards.1))?.as_ref().ok().map(|set| set.game.as_str());
            ctx.state.app_name(app).or_else(read).unwrap_or_default().to_owned()
        });
        self.badge_head(ui, ctx, id, name, game.as_deref());
        ui.add_space(15.0);
        let all = Rect::from_min_size(pos2(ui.max_rect().center().x - WIDE.min(ui.max_rect().width()) / 2.0, ui.cursor().top()), vec2(WIDE.min(ui.max_rect().width()), f32::INFINITY));
        let mut page = ui.new_child(egui::UiBuilder::new().max_rect(all).layout(Layout::top_down(Align::Min)));
        page.spacing_mut().item_spacing = Vec2::ZERO;
        match section {
            Section::Cards => self.steam_card_set(&mut page, t, ctx, id, mine),
            _ => self.steam_badge_list(&mut page, t, ctx, id),
        }
        let end = page.min_rect().bottom();
        ui.allocate_rect(Rect::from_min_max(pos2(all.left(), all.top()), pos2(all.right(), end.max(all.top()))), Sense::hover());
        web::end(ui, top, 40.0);
        self.crafting_box(ui, t, ctx);
        true
    }

    /// Whose page it is and the way back, on a veil 102 high.
    fn badge_head(&self, ui: &mut Ui, ctx: &mut Ctx, id: SteamId, name: &str, game: Option<&str>) {
        let (head, _) = ui.allocate_exact_size(vec2(ui.available_width(), 102.0), Sense::hover());
        let p = ui.painter().clone();
        p.rect_filled(head, CornerRadius::ZERO, hex(0x3a3e47).gamma_multiply(0.5));
        let picture = Rect::from_min_size(head.min + vec2(29.0, 18.0), Vec2::splat(68.0));
        let persona = ctx.state.persona(id);
        s::avatar_in(ui, picture, &model::art::avatar_full(persona.avatar_hash.as_deref()), None);
        let mut x = picture.right() + 22.0;
        let to_profile = web::link_at(ui, "badges-owner", pos2(x, head.top() + 55.0), name, w::font(26.0), Color32::WHITE);
        x = to_profile.rect.right() + 7.0;
        let mut to = (to_profile.clicked() || web::spot(ui, "badges-avatar", picture, name).clicked()).then(|| id.to_string());
        let mut step = |id_: &str, word: &str| {
            x = s::line(&p, pos2(x, head.top() + 58.0), Align::Min, "»", w::font(16.0), hex(0x828282)).right() + 4.0;
            let link = web::link_at(ui, id_, pos2(x, head.top() + 59.0), word, w::font(14.0), hex(0xebebeb));
            x = link.rect.right() + 4.0;
            link.clicked()
        };
        if step("badges-all", t!("Badges")) {
            to = Some(format!("{id}/{}", Section::Badges.slug()));
        }
        let (app, foil) = self.cards;
        if let Some(game) = game.filter(|g| !g.is_empty())
            && step("badges-game", game)
        {
            to = Some(format!("{id}/cards/{app}"));
        }
        // Steam leads to the other set from a card only.
        if game.is_some() {
            let label = if foil { t!("Normal badge") } else { t!("Foil badge") };
            let wide = p.layout_no_wrap(label.to_owned(), w::font(14.0), TEXT).size().x;
            if web::link_at(ui, "badges-foil", pos2(head.right() - 29.0 - wide, head.top() + 59.0), label, w::font(14.0), hex(0xebebeb)).clicked() {
                to = Some(format!("{id}/cards/{app}{}", if foil { "" } else { "/foil" }));
            }
        }
        if let Some(to) = to {
            ctx.navigate("profile", Some(to));
        }
    }

    fn steam_badge_list(&mut self, ui: &mut Ui, t: &Theme, ctx: &mut Ctx, id: SteamId) {
        self.request_social(ctx, id);
        let turned_to = self.badges.list.as_ref().filter(|l| l.0 == id).map(|l| Ok(l.1.clone()));
        let b = match turned_to.or_else(|| ctx.state.badges.get(&id).cloned()) {
            None => return skeleton_rows(ui, t, 146.0),
            Some(Err(e)) => return hidden(ui, t, &e, t!("These badges are hidden")),
            Some(Ok(b)) => b,
        };
        level_block(ui, t, &b);
        let (head, _) = ui.allocate_exact_size(vec2(ui.available_width(), 46.0), Sense::hover());
        let y = head.top() + 15.0;
        s::line(ui.painter(), pos2(head.left(), y), Align::Min, t!("Badges"), s::font_light(24.0), BLUE);
        // Steam sorts them, and what is lit is what it has sent.
        let mut to = None;
        let mut x = head.right() - 8.0;
        for (order, label) in [(BadgeOrder::Rarity, t!("Rarity|badges")), (BadgeOrder::Name, "A - Z"), (BadgeOrder::Completed, t!("Completed|badges"))] {
            let wide = ui.painter().layout_no_wrap(label.to_owned(), w::font(14.0), TEXT).size().x;
            let link = web::link_at(ui, ("badges-order", label), pos2(x - wide, y), label, w::font(14.0), hex(0xebebeb));
            if b.order == order {
                ui.painter().hline(link.rect.x_range(), y + 8.5, Stroke::new(1.0, hex(0xebebeb)));
            }
            if link.clicked() {
                to = Some((order, 1));
            }
            x -= wide + 20.0;
        }
        s::line(ui.painter(), pos2(x, y), Align::Max, t!("Sort by|badges"), w::font(14.0), TEXT);
        if b.items.is_empty() {
            return web::paragraph(ui, t!("No badges yet."), w::font(14.0), 20.0, TEXT, 0);
        }
        let pages = |ui: &mut Ui, place: &str| {
            if b.pages < 2 {
                return None;
            }
            ui.add_space(9.0);
            let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 25.0), Sense::hover());
            ui.add_space(9.0);
            ui.painter().rect_filled(row, CornerRadius::same(3), Color32::from_black_alpha(51));
            web_parts::pages_at(ui, ("badges", place), row.left() + 5.0..=row.right() - 5.0, row.center().y, (hex(0x747474), hex(0x747474)), &b.showing, b.page, b.pages)
        };
        to = to.or(pages(ui, "top").map(|page| (b.order, page)));
        for (i, badge) in b.items.iter().enumerate() {
            if badge_row(ui, t, i, badge) {
                open_badge(ctx, id, badge);
            }
        }
        to = to.or(pages(ui, "bottom").map(|page| (b.order, page)));
        if let Some((order, page)) = to {
            let first = (order, page) == (BadgeOrder::default(), 1);
            self.badges.wanted = (!first).then_some((id, order, page));
            if first {
                self.badges.list = None;
            }
            ctx.send(Command::LoadBadges { steam_id: id, language: i18n::language().steam_name().into(), order, page });
            ui.scroll_to_rect(head, Some(Align::TOP));
        }
    }

    /// A game's cards on this profile: the badge, what the next level needs, and
    /// every card, the missing ones as an empty place.
    fn steam_card_set(&mut self, ui: &mut Ui, t: &Theme, ctx: &mut Ctx, id: SteamId, mine: bool) {
        let (app, foil) = self.cards;
        if self.badges.set.is_none_or(|(set, _)| set != (id, app, foil)) {
            self.ask_card_set(ctx, (id, app, foil));
        }
        let set = match ctx.state.card_sets.get(&(id, app, foil)).cloned() {
            None => return skeleton_rows(ui, t, 180.0),
            Some(Err(e)) => return hidden(ui, t, &e, t!("This card collection is hidden")),
            Some(Ok(set)) => set,
        };
        let ground = ui.painter().add(Shape::Noop);
        let from = ui.cursor().min;
        let wide = ui.available_width();
        let p = ui.painter().clone();
        let right = from.x + wide - 14.0;
        s::line(&p, from + vec2(14.0, 26.0), Align::Min, &set.title, s::font_light(20.0), Color32::WHITE);
        for (i, note) in [&set.playtime, &set.drops].into_iter().filter(|n| !n.is_empty()).enumerate() {
            s::line(&p, pos2(right, from.y + 17.0 + 14.0 * i as f32), Align::Max, note, w::font(12.0), hex(0x7b7b7c));
        }
        rule(&p, from + vec2(5.0, 42.0), wide - 10.0);
        let box_at = Rect::from_min_size(from + vec2(12.0, 54.0), vec2(296.0, 82.0));
        match (&set.badge, &set.first) {
            (Some(badge), _) => badge_box(ui, t, box_at, badge),
            (None, first) => empty_box(&p, box_at.with_max_y(box_at.top() + 66.0), first.as_ref()),
        }
        let craft = if mine { self.next_level(ui, t, ctx, &set, pos2(from.x + wide - 14.0, from.y + 136.0)) } else { None };
        let mut y = from.y + 153.0;
        // Light from the line over the cards.
        let inside = |x: f32| (wide / 2.0 - (x - from.x - wide / 2.0).abs()).max(0.0);
        let (light, light_top) = (p.add(Shape::Noop), y);
        p.add(s::shaded(Rect::from_min_size(pos2(from.x + 2.0, y), vec2(wide - 4.0, 1.0)), 48, 1, 0.0, |at| hex(0x35465e).gamma_multiply((inside(at.x) / 57.0).min(1.0))));
        y += 24.0;
        let per = (((wide - 12.0 + 8.0) / STEP.x) as usize).max(1);
        for (i, card) in set.cards.iter().enumerate() {
            card_place(ui, t, Rect::from_min_size(pos2(from.x + 12.0 + STEP.x * (i % per) as f32, y + STEP.y * (i / per) as f32), CARD), card);
        }
        y += STEP.y * set.cards.len().div_ceil(per) as f32;
        if mine {
            for card in set.cards.iter().filter(|c| c.count == 0) {
                let row = Rect::from_min_size(pos2(from.x + 2.0, y), vec2(wide - 4.0, 130.0));
                if to_collect(ui, t, row, card) {
                    open_market(ctx, card);
                }
                y = row.bottom();
            }
        }
        let all = Rect::from_min_max(from, pos2(from.x + wide, y));
        p.set(light, s::shaded(Rect::from_min_max(pos2(from.x + 2.0, light_top), pos2(from.x + wide - 2.0, (light_top + 460.0).min(y - 2.0))), 48, 23, 0.0, |at| {
            let (a, b) = ((inside(at.x) / 125.0).min(1.0), (at.y - light_top - 100.0) / 360.0);
            let down = if b < 0.0 { 1.0 + 0.7 * b } else { 1.0 - b * b };
            Color32::from_white_alpha((18.0 * a * a * (3.0 - 2.0 * a) * down) as u8)
        }));
        p.set(ground, Shape::Vec(vec![Shape::rect_filled(all, CornerRadius::same(5), hex(0x1d1e1f)), Shape::rect_stroke(all.shrink(1.0), CornerRadius::same(5), Stroke::new(2.0, Color32::from_black_alpha(120)), StrokeKind::Inside)]));
        ui.allocate_rect(all, Sense::hover());
        if let Some(craft) = craft
            && self.badges.crafting.is_none()
        {
            // More cards turn when several levels are made, as in Steam up to five sets.
            let sets = craft.levels.clamp(1, 5) as usize;
            let pictures = std::iter::repeat_n(&set.cards, sets).flatten().map(|c| c.image.clone()).collect();
            self.badges.crafting = Some(Crafting { app, foil, since: ui.input(|i| i.time), pictures, done: None });
            ctx.send(Command::CraftBadge { app_id: app, foil, craft });
        }
    }

    /// The next level with the button that makes it, its right bottom at
    /// `corner`. Returns what is to be crafted.
    fn next_level(&self, ui: &mut Ui, t: &Theme, ctx: &Ctx, set: &CardSet, corner: egui::Pos2) -> Option<model::Craft> {
        let buttons = if set.craft.is_empty() { 0.0 } else { 178.0 };
        let place = Rect::from_min_size(pos2(corner.x - buttons - 250.0, corner.y - 70.0), vec2(250.0, 70.0));
        if let Some(next) = &set.next {
            badge_box(ui, t, place, next);
        }
        let total = set.cards.len();
        let have = set.cards.iter().filter(|c| c.count > 0).count();
        let words = if set.progress.is_empty() { t!("{n} of {total} cards collected", n = have, total = total) } else { set.progress.clone() };
        let y = if set.next.is_some() { place.top() - 11.0 } else { place.bottom() - 8.0 };
        let (x, align) = if set.next.is_some() { (place.left(), Align::Min) } else { (corner.x, Align::Max) };
        s::line(ui.painter(), pos2(x, y), align, &words, w::font(13.0), if have == total { BLUE } else { TEXT });
        let mut picked = None;
        let read = self.badges.set.is_some_and(|(_, there)| there);
        let ready = !set.craft.is_empty() && s::settled(ui, "craft") && read && ctx.state.link == client::Link::Online;
        let high = (70.0 - 4.0 * set.craft.len().saturating_sub(1) as f32) / set.craft.len().max(1) as f32;
        for (i, craft) in set.craft.iter().enumerate() {
            let rect = Rect::from_min_size(pos2(corner.x - 166.0, corner.y - 70.0 + (high + 4.0) * i as f32), vec2(166.0, high));
            let label = if craft.label.is_empty() { t!("Craft badge") } else { &craft.label };
            let resp = ui.add_enabled_ui(ready, |ui| craft_button(ui, ("craft", i), rect, label)).inner;
            if resp.clicked() {
                picked = Some(craft.clone());
            }
        }
        picked
    }

    fn ask_card_set(&mut self, ctx: &Ctx, set: CardsOf) {
        self.badges.set = Some((set, false));
        let (steam_id, app_id, foil) = set;
        ctx.send(Command::LoadCardSet { steam_id, app_id, foil, language: i18n::language().steam_name().into() });
    }

    pub(in super::super) fn steam_badges_event(&mut self, event: &client::Event, ctx: &mut Ctx) {
        match event {
            client::Event::BadgeCrafted { app_id, foil, result } => {
                if let Some(crafting) = self.badges.crafting.as_mut().filter(|c| (c.app, c.foil) == (*app_id, *foil)) {
                    crafting.done = Some(result.clone());
                    self.read_after_craft(ctx, *app_id, *foil);
                }
            }
            client::Event::CardSet { steam_id, app_id, foil, .. } => {
                if let Some((set, there)) = &mut self.badges.set {
                    *there |= *set == (*steam_id, *app_id, *foil);
                }
            }
            client::Event::Badges { steam_id, order, page, result } if self.badges.wanted == Some((*steam_id, *order, *page)) => match result {
                Ok(badges) => self.badges.list = Some((*steam_id, badges.clone())),
                Err(e) => ctx.toast(i18n::tr_dyn(e)),
            },
            _ => {}
        }
    }

    /// Whatever Steam said to the craft, or didn't: the page of the set and the list
    /// are read again. Until the set is there nothing else can be crafted.
    fn read_after_craft(&mut self, ctx: &Ctx, app: AppId, foil: bool) {
        let me = ctx.state.steam_id;
        self.ask_card_set(ctx, (me, app, foil));
        self.ask_badges(ctx, me);
    }

    /// The first page of the list, and the one that was turned to.
    fn ask_badges(&self, ctx: &Ctx, id: SteamId) {
        let turned_to = self.badges.wanted.filter(|w| w.0 == id).map(|w| (w.1, w.2));
        for (order, page) in std::iter::once((BadgeOrder::default(), 1)).chain(turned_to) {
            ctx.send(Command::LoadBadges { steam_id: id, language: i18n::language().steam_name().into(), order, page });
        }
    }

    /// The badges once more, and the set of cards that is shown.
    pub(in super::super) fn reload_badges(&mut self, ctx: &Ctx, id: SteamId) {
        self.badges.opened();
        self.ask_badges(ctx, id);
    }

    fn crafting_box(&mut self, ui: &Ui, t: &Theme, ctx: &mut Ctx) {
        let now = ui.input(|i| i.time);
        if let Some(crafting) = self.badges.crafting.as_mut().filter(|c| c.done.is_none() && now > c.since + LONGEST) {
            crafting.done = Some(Err(Miss::Unknown));
            let (app, foil) = (crafting.app, crafting.foil);
            self.read_after_craft(ctx, app, foil);
        }
        let Some(crafting) = &self.badges.crafting else { return };
        let time = (now - crafting.since) as f32;
        let step = COME / crafting.pictures.len().max(1) as f32;
        // The badge comes up half a second before the last card is gone.
        let turning = time < step * crafting.pictures.len().saturating_sub(1) as f32 + TURN - 0.5;
        let done = crafting.done.clone().filter(|d| d.is_err() || !turning);
        let modal = w::modal(ui.ctx(), egui::Id::unique("steam-craft")).show(ui.ctx(), |ui| {
            ui.spacing_mut().item_spacing = Vec2::ZERO;
            if let Some(Err(why)) = done {
                ui.set_width(s::dialog_width(ui.ctx(), 480.0));
                s::dialog_title(ui, t!("Craft badge"), false);
                s::dialog_text(ui, match why {
                    Miss::Refused(_) => t!("The badge could not be crafted. Try again later."),
                    Miss::Nothing => t!("Steam didn't answer, and the badge was not crafted."),
                    Miss::Unknown => t!("Steam didn't answer, so the badge may have been crafted all the same. The page behind this shows what you have now: look at it before you craft again."),
                });
                return s::dialog_choice(ui, &[(t!("Close"), s::Look::Grey, true)], Some(0)).is_some();
            }
            ui.set_width(s::dialog_width(ui.ctx(), 852.0));
            s::dialog_title(ui, t!("Craft badge"), false);
            // It begins 600 high and grows with what came with the badge.
            let most = (ui.ctx().content_rect().height() - 170.0).max(120.0);
            let room = most.min(600.0);
            let (stage, _) = ui.allocate_exact_size(vec2(ui.available_width(), 0.0), Sense::hover());
            let stage = Rect::from_min_size(stage.min, vec2(stage.width(), room));
            ui.painter().add(s::shaded(stage, 24, 20, 0.0, |at| {
                let far = (at - stage.center_top()).length() / (0.48 * stage.width());
                hex(0x6696e1).gamma_multiply(0.8 * (1.0 - far).clamp(0.0, 1.0))
            }));
            let word = if done.is_some() { t!("Badge crafted") } else { t!("Crafting your badge…") };
            s::line(ui.painter(), stage.center_top() + vec2(0.0, 46.0), Align::Center, word, s::font_light(24.0), Color32::WHITE);
            let mut close = false;
            egui::ScrollArea::vertical().id_salt("steam-craft").max_height(most).min_scrolled_height(room).auto_shrink([false, true]).show(ui, |ui| match &done {
                Some(Ok(badge)) => {
                    ui.set_min_height(room);
                    ui.add_space(93.0);
                    crafted_badge(ui, t, badge);
                    close = ui.vertical_centered(|ui| s::button(ui, t!("Close"), s::Look::Grey).clicked()).inner;
                    ui.add_space(24.0);
                }
                _ => {
                    ui.allocate_exact_size(vec2(ui.available_width(), room), Sense::hover());
                    if turning {
                        turning_cards(ui, stage.center_top() + vec2(0.0, 93.0), &crafting.pictures, step, time);
                    } else {
                        s::busy_ring(ui, stage.center_top() + vec2(0.0, 220.0), 24.0, 4.0);
                    }
                }
            });
            close
        });
        // Steam's box can't be left before the answer is there.
        if modal.inner || done.is_some() && modal.should_close() {
            self.badges.crafting = None;
        }
    }
}

/// The line under a title: black, with light under it.
fn rule(p: &egui::Painter, from: egui::Pos2, wide: f32) {
    p.hline(from.x..=from.x + wide, from.y + 0.5, Stroke::new(1.0, Color32::BLACK));
    p.hline(from.x..=from.x + wide, from.y + 1.5, Stroke::new(1.0, hex(0x333333)));
}

/// Level, XP and how far it is to the next one, 76 high with 24 after it.
fn level_block(ui: &mut Ui, t: &Theme, b: &model::Badges) {
    let (all, _) = ui.allocate_exact_size(vec2(ui.available_width(), 76.0), Sense::hover());
    ui.add_space(24.0);
    let p = ui.painter().clone();
    p.rect_filled(all, CornerRadius::same(4), hex(0x1d1e20));
    // Dark at the top and the left, light at the other two sides.
    let edge = all.shrink(0.5);
    for (points, color) in [([edge.left_bottom(), edge.left_top(), edge.right_top()], 0x1a1819), ([edge.right_top(), edge.right_bottom(), edge.left_bottom()], 0x515153)] {
        p.add(Shape::line(points.into(), Stroke::new(1.0, hex(color))));
    }
    let y = all.top() + 37.0;
    let words = s::line(&p, pos2(all.left() + 33.0, y), Align::Min, t!("Level"), w::font(17.0), hex(0xe1e1e1));
    let ring = Rect::from_center_size(pos2(words.right() + 21.0, y), Vec2::splat(38.0));
    level_badge(&mut ui.new_child(egui::UiBuilder::new().max_rect(ring)), t, b.level);
    let xp = s::line(&p, pos2(ring.right() + 13.0, y), Align::Min, &b.xp, w::font(17.0), hex(0xe1e1e1));
    if !b.next.is_empty() {
        let room = Rect::from_min_max(pos2(xp.right() + 45.0, all.top()), pos2(all.right() - 66.0, all.bottom()));
        s::line(&p, pos2(room.center().x, all.top() + 29.0), Align::Center, &b.next, w::font(14.0), TEXT);
        let bar = Rect::from_min_size(pos2(room.left(), all.top() + 45.0), vec2(room.width().max(0.0), 10.0));
        p.rect_filled(bar, CornerRadius::same(5), hex(0x58595e));
        let done = bar.with_max_x(bar.left() + bar.width() * b.progress.clamp(0.0, 1.0));
        if done.width() >= 1.0 {
            // Light from above, and a dark edge under it.
            let round = |top, bottom| CornerRadius { nw: top, sw: bottom, ne: 0, se: 0 };
            p.rect_filled(done, round(5, 5), hex(0x1d1d1d));
            w::gradient_rounded(&p, done.with_max_y(done.top() + 8.0), hex(0x8c888a), hex(0x454545), false, round(5, 3));
            p.hline(done.left() + 3.0..=done.right(), done.top() + 0.5, Stroke::new(1.0, hex(0xb2b0b1)));
        }
    }
}

/// A badge of the list. True when it was clicked.
fn badge_row(ui: &mut Ui, t: &Theme, i: usize, badge: &Badge) -> bool {
    let high = if badge.cards.is_empty() { 146.0 } else { 182.0 };
    let (all, _) = ui.allocate_exact_size(vec2(ui.available_width(), high), Sense::hover());
    ui.add_space(31.0);
    if !ui.is_rect_visible(all) {
        return false;
    }
    let resp = web::spot(ui, ("badge", i), all, &badge.title);
    let lit = resp.hovered() || resp.has_focus();
    let p = ui.painter().clone();
    if lit {
        p.rect_filled(all, CornerRadius::same(5), hex(0x1d1e1f));
        p.rect_stroke(all, CornerRadius::same(5), Stroke::new(1.0, BLUE), StrokeKind::Inside);
    } else {
        w::gradient_rounded(&p, all, hex(0x383939), Color32::BLACK, false, CornerRadius::same(5));
        w::gradient_rounded(&p, all.shrink(2.0), hex(0x232424), hex(0x141414), false, CornerRadius::same(5));
    }
    let from = all.min;
    let mut right = all.right() - 14.0;
    for (n, note) in badge.notes.iter().enumerate() {
        let line = s::line(&p, pos2(all.right() - 14.0, from.y + 17.0 + 14.0 * n as f32), Align::Max, note, w::font(12.0), hex(0x7b7b7c));
        right = right.min(line.left() - 12.0);
    }
    let title = web::cut(&p, &badge.title, s::font_light(20.0), Color32::WHITE, right - from.x - 110.0);
    let end = s::galley(&p, from + vec2(14.0, 26.0), Align::Min, title, Color32::WHITE).right();
    if lit {
        s::line(&p, pos2(end + 6.0, from.y + 28.0), Align::Min, t!("View details"), w::font(12.0), hex(0x6ca1d5));
    }
    rule(&p, from + vec2(5.0, 42.0), all.width() - 10.0);
    let icon = Rect::from_min_size(from + vec2(12.0, 54.0), Vec2::splat(80.0));
    match &badge.icon {
        Some(url) => {
            if !w::paint_contain(ui, icon, url, Align2::CENTER_CENTER) {
                w::skeleton(ui, t, icon, CornerRadius::same(4));
            }
        }
        None => _ = p.circle_stroke(icon.center(), 34.0, Stroke::new(2.0, hex(0x656565))),
    }
    badge_words(&p, pos2(icon.right() + 24.0, from.y + 67.0), 178.0, 2, [&badge.title, &badge.detail, &badge.unlocked]);
    let mut x = from.x + 308.0;
    let info = if badge.progress.is_empty() { all.right() - 12.0 } else { all.right() - 114.0 };
    if !badge.craft.is_empty() {
        let button = Rect::from_min_max(pos2(x, from.y + 54.0), pos2(info, from.y + 124.0));
        if craft_button(ui, ("badge-craft", i), button, &badge.craft).clicked() {
            return true;
        }
    } else {
        for (url, there) in badge.cards.iter().take(((info - x) / 100.0) as usize) {
            let place = Rect::from_min_size(pos2(x, from.y + 56.0), vec2(98.0, 114.0));
            card_picture(ui, t, place, url, *there);
            x += 100.0;
        }
    }
    if !badge.progress.is_empty() {
        let mut job = egui::text::LayoutJob::simple(badge.progress.clone(), w::font(13.0), TEXT, 92.0);
        job.halign = Align::Center;
        p.galley(pos2(all.right() - 58.0, from.y + 74.0), p.layout_job(job), TEXT);
    }
    resp.clicked()
}

/// The name of a badge in at most `rows` lines, its level, and when it was unlocked:
/// a date with its hour takes two lines.
fn badge_words(p: &egui::Painter, mut at: egui::Pos2, wide: f32, rows: usize, [name, level, unlocked]: [&str; 3]) {
    for (text, size, high, rows, color) in [(name, 14.0, 16.0, rows, Color32::WHITE), (level, 14.0, 16.0, 1, TEXT), (unlocked, 12.0, 14.0, 2, TEXT)] {
        let format = egui::TextFormat { line_height: Some(high), ..egui::TextFormat::simple(w::font(size), color) };
        let mut job = egui::text::LayoutJob::single_section(text.to_owned(), format);
        job.wrap = egui::text::TextWrapping { max_width: wide, max_rows: rows, ..Default::default() };
        let text = p.layout_job(job);
        let high = text.size().y;
        p.galley(at, text, color);
        at.y += high;
    }
}

/// A badge with its picture in a thin frame.
fn badge_box(ui: &Ui, t: &Theme, rect: Rect, badge: &CardBadge) {
    let p = ui.painter();
    p.rect_stroke(rect, CornerRadius::same(3), Stroke::new(1.0, EDGE), StrokeKind::Inside);
    let size = rect.height().min(82.0) - 2.0;
    let icon = Rect::from_min_size(rect.min + vec2(13.0, 1.0), Vec2::splat(size));
    match &badge.icon {
        Some(url) => {
            if !w::paint_contain(ui, icon, url, Align2::CENTER_CENTER) {
                w::skeleton(ui, t, icon, CornerRadius::same(4));
            }
        }
        None => _ = p.circle_stroke(icon.center(), 0.42 * size, Stroke::new(2.0, hex(0x656565))),
    }
    let x = icon.right() + if rect.width() > 260.0 { 24.0 } else { 12.0 };
    let top = rect.center().y - if badge.unlocked.is_empty() { 16.0 } else { 27.0 };
    badge_words(p, pos2(x, top), rect.right() - 6.0 - x, 1, [&badge.name, &badge.level, &badge.unlocked]);
}

/// The place of a badge that was never crafted.
fn empty_box(p: &egui::Painter, rect: Rect, first: Option<&CardBadge>) {
    p.rect_stroke(rect, CornerRadius::same(3), Stroke::new(1.0, EDGE), StrokeKind::Inside);
    let center = rect.min + vec2(43.0, 32.0);
    let ring: Vec<egui::Pos2> = (0..=48).map(|i| center + 24.0 * Vec2::angled(i as f32 * std::f32::consts::TAU / 48.0)).collect();
    p.extend(Shape::dashed_line(&ring, Stroke::new(2.0, hex(0x656565)), 6.0, 4.0));
    let words = first.map_or([t!("No badge crafted yet."), ""], |f| [&f.name, &f.level]);
    for (i, word) in words.into_iter().enumerate() {
        s::line(p, rect.min + vec2(83.0, 21.0 + 16.0 * i as f32), Align::Min, word, w::font(14.0), hex(0x5c5c5c));
    }
}

/// The blue button that crafts.
fn craft_button(ui: &Ui, id: impl std::hash::Hash + std::fmt::Debug, rect: Rect, label: &str) -> egui::Response {
    let resp = web::spot(ui, id, rect, label);
    let k = web::over(ui, &resp);
    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::same(5), w::mix(BLUE, hex(0x5ea3e8), k));
    p.rect_stroke(rect, CornerRadius::same(5), Stroke::new(1.0, hex(0x27629d)), StrokeKind::Inside);
    let text = web::cut(p, label, w::font(17.0), Color32::WHITE, rect.width() - 12.0);
    s::galley(p, rect.center() + vec2(1.0, 1.0), Align::Center, text.clone(), hex(0x3c6dab).gamma_multiply(0.6));
    s::galley(p, rect.center(), Align::Center, text, Color32::WHITE);
    s::focus(ui, &resp, rect, 5);
    resp
}

/// The picture of a card. A missing one shows faintly in a dashed frame.
fn card_picture(ui: &Ui, t: &Theme, rect: Rect, url: &str, there: bool) {
    if there {
        if !w::paint_cover(ui, rect, url, CornerRadius::ZERO) {
            w::skeleton(ui, t, rect, CornerRadius::ZERO);
        }
        return;
    }
    let p = ui.painter();
    // A tenth of the picture is left.
    w::paint_cover(ui, rect, url, CornerRadius::same(3));
    p.rect_filled(rect, CornerRadius::same(3), hex(0x101010).gamma_multiply(0.9));
    let c = [rect.left_top(), rect.right_top(), rect.right_bottom(), rect.left_bottom(), rect.left_top()];
    p.extend(Shape::dashed_line(&c, Stroke::new(1.0, hex(0x504b45)), 3.0, 2.0));
}

/// A card with its name, its place in the set and how many there are.
fn card_place(ui: &Ui, t: &Theme, rect: Rect, card: &Card) {
    if !ui.is_rect_visible(rect.expand(40.0)) {
        return;
    }
    let resp = ui.interact(rect, ui.scope_id().with(("card", rect.left() as i32, &card.name, &card.series)), Sense::hover());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, format!("{}, {}", card.name, card.count)));
    card_picture(ui, t, rect, &card.image, card.count > 0);
    let p = ui.painter();
    let count = if card.count > 0 { s::line(p, pos2(rect.right() - 2.0, rect.bottom() + 10.0), Align::Max, &format!("({})", card.count), w::font(14.0), DEAD).width() + 6.0 } else { 0.0 };
    for (y, text, room) in [(10.0, &card.name, count), (28.0, &card.series, 0.0)] {
        s::galley(p, pos2(rect.left() + 2.0, rect.bottom() + y), Align::Min, web::cut(p, text, w::font(14.0), DEAD, rect.width() - 4.0 - room), DEAD);
    }
}

/// A missing card, with the way to its page in the Market. True when that is wanted.
fn to_collect(ui: &Ui, t: &Theme, row: Rect, card: &Card) -> bool {
    let p = ui.painter();
    w::gradient(p, row, hex(0x282c2f), hex(0x1d1e20), false);
    p.hline(row.x_range(), row.top() + 0.5, Stroke::new(1.0, hex(0x33485d)));
    let picture = Rect::from_min_size(row.min + vec2(8.0, 9.0), vec2(98.0, 113.0));
    if w::paint_cover(ui, picture, &card.image, CornerRadius::ZERO) {
        p.rect_filled(picture, CornerRadius::ZERO, hex(0x232628).gamma_multiply(0.7));
    } else {
        w::skeleton(ui, t, picture, CornerRadius::ZERO);
    }
    let x = picture.right() + 18.0;
    for (y, text, color) in [(20.0, &card.name, hex(0x8c8c8c)), (38.0, &card.series, DEAD)] {
        s::galley(p, pos2(x, row.top() + y), Align::Min, web::cut(p, text, w::font(14.0), color, 280.0), color);
    }
    let label = t!("View in Community Market");
    let wide = p.layout_no_wrap(label.to_owned(), w::font(15.0), TEXT).size().x + 30.0;
    let button = Rect::from_min_size(pos2(row.right() - 16.0 - wide, row.top() + 12.0), vec2(wide, 32.0));
    let resp = web::spot(ui, ("card-market", &card.name, &card.series), button, label);
    let k = web::over(ui, &resp);
    p.rect_filled(button, CornerRadius::same(2), w::mix(hex(0x32353c), hex(0x464d58), k));
    s::line(p, button.center(), Align::Center, label, w::font(15.0), w::mix(hex(0xb8bcbf), Color32::WHITE, k));
    s::focus(ui, &resp, button, 2);
    resp.clicked()
}

/// The page of a card in the Market, where it is bought. Without Steam's own
/// address the Market is searched for its name.
fn open_market(ctx: &mut Ctx, card: &Card) {
    if card.market.is_empty() {
        ctx.navigate(crate::steam::market::PAGE, Some(format!("search/753/{}", card.name)));
    } else if let Some(action) = crate::links::web_action(&card.market) {
        ctx.act(action);
    }
}

/// The cards as they fly in, turn round a point under them and go out. `top` is
/// the middle of their upper edge at rest.
fn turning_cards(ui: &Ui, top: egui::Pos2, pictures: &[String], step: f32, time: f32) {
    for (i, url) in pictures.iter().enumerate() {
        let k = (time - step * i as f32) / TURN;
        if !(0.0..1.0).contains(&k) {
            continue;
        }
        let near = egui::emath::ease_in_ease_out((k / 0.16).min(1.0));
        let size = vec2(180.0, 207.0) * (2.0 - near);
        let seen = near.min(((1.0 - k) / 0.2).min(1.0));
        let rect = Rect::from_min_size(pos2(top.x - size.x / 2.0, egui::lerp(top.y - 160.0..=top.y, near)), size);
        let turn = (1.0 - k) * 411.0_f32.to_radians();
        let pin = vec2(0.5, 230.0 / size.y);
        egui::Image::new(url.as_str()).rotate(turn, pin).tint(Color32::WHITE.gamma_multiply(seen)).show_loading_spinner(false).paint_at(ui, rect);
    }
    ui.ctx().request_repaint();
}

/// The new badge, the level and what came with it.
fn crafted_badge(ui: &mut Ui, t: &Theme, badge: &Crafted) {
    let middle = ui.max_rect().center().x;
    let row = |ui: &mut Ui, wide: f32, high: f32| {
        let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), high), Sense::hover());
        Rect::from_center_size(pos2(middle, line.center().y), vec2(wide.min(line.width()), high))
    };
    let out = row(ui, 414.0, 130.0);
    let p = ui.painter().clone();
    w::gradient_rounded(&p, out, hex(0x474745), hex(0x2b2b2a), false, CornerRadius::same(3));
    p.hline(out.x_range(), out.top() + 0.5, Stroke::new(1.0, hex(0x7d7c7a)));
    let inner = out.shrink2(vec2(13.0, 14.0));
    p.rect_filled(inner, CornerRadius::same(3), hex(0x262627));
    p.rect_stroke(inner, CornerRadius::same(3), Stroke::new(1.0, hex(0x6f6c6c)), StrokeKind::Inside);
    let icon = Rect::from_min_size(pos2(inner.left() + 18.0, inner.center().y - 40.0), Vec2::splat(80.0));
    if !w::paint_contain(ui, icon, &badge.icon, Align2::CENTER_CENTER) {
        w::skeleton(ui, t, icon, CornerRadius::same(4));
    }
    let x = icon.right() + 16.0;
    let room = inner.right() - 8.0 - x;
    s::galley(&p, pos2(x, inner.center().y - 19.0), Align::Min, web::cut(&p, &badge.name, w::font(17.0), hex(0xe1e1e1), room), hex(0xe1e1e1));
    let xp = s::line(&p, pos2(x, inner.center().y + 2.0), Align::Min, &format!("XP {}", badge.xp), w::font(13.0), hex(0x6e6e6e));
    if badge.time > 0 {
        s::line(&p, pos2(xp.right() + 6.0, xp.center().y), Align::Min, &ui::date_time(badge.time), w::font(11.0), hex(0x6280a9));
    }
    s::galley(&p, pos2(x, inner.center().y + 20.0), Align::Min, web::cut(&p, &badge.game, w::font(13.0), hex(0x6280a9), room), hex(0x6280a9));
    ui.add_space(30.0);
    let line = row(ui, 540.0, 2.0);
    p.add(s::shaded(line, 12, 1, 0.0, |at| Color32::from_white_alpha((60.0 * (1.0 - ((at.x - middle) / 270.0).powi(2)).max(0.0)) as u8)));
    ui.add_space(24.0);
    if let Some(level) = badge.level {
        let line = row(ui, 400.0, 40.0);
        let text = p.layout_no_wrap(t!("Level {n} achieved", n = level), w::font(17.0), hex(0xbbbaba));
        let left = middle - (text.size().x + 52.0) / 2.0;
        level_badge(&mut ui.new_child(egui::UiBuilder::new().max_rect(Rect::from_min_size(pos2(left, line.top()), Vec2::splat(38.0)))), t, level);
        s::galley(&p, pos2(left + 52.0, line.center().y), Align::Min, text, hex(0xbbbaba));
        ui.add_space(14.0);
    }
    for gift in &badge.gifts {
        let label = if gift.label.is_empty() { 0.0 } else { 18.0 };
        let all = row(ui, 343.0, 80.0 + label);
        p.rect_filled(all, CornerRadius::same(3), hex(0x5e8aca));
        s::line(&p, pos2(all.left() + 9.0, all.top() + 10.0), Align::Min, &gift.label, w::font(13.0), Color32::WHITE);
        let body = Rect::from_min_max(all.min + vec2(1.0, 1.0 + label), all.max - vec2(1.0, 1.0));
        p.rect_filled(body, CornerRadius::same(3), hex(0x282d39));
        let rare = match gift.rarity {
            2 => Some(hex(0x70b04a)),
            3 => Some(hex(0x9e2020)),
            4 => Some(hex(0x8650ac)),
            5 => Some(hex(0x505fac)),
            6 => Some(hex(0xe46100)),
            _ => None,
        };
        if let Some(color) = rare {
            p.rect_stroke(body, CornerRadius::same(3), Stroke::new(2.0, color.gamma_multiply(0.6)), StrokeKind::Inside);
        }
        let picture = Rect::from_min_size(body.min + vec2(8.0, 8.0), Vec2::splat(62.0));
        w::paint_contain(ui, picture, &gift.image, Align2::CENTER_CENTER);
        let x = picture.right() + 8.0;
        for (y, text, color) in [(14.0, &gift.title, hex(0xbbbaba)), (31.0, &gift.about, rare.unwrap_or(hex(0x6e6e6e)))] {
            s::galley(&p, pos2(x, picture.top() + y), Align::Min, web::cut(&p, text, w::font(13.0), color, body.right() - 8.0 - x), color);
        }
        ui.add_space(14.0);
    }
    ui.add_space(12.0);
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Bench {
        profile: Profile,
        state: client::State,
        egui: egui::Context,
        time: f64,
        sent: Vec<Command>,
        actions: Vec<extensions::Action>,
    }

    impl Bench {
        /// The page of a set, which Steam has just sent.
        fn new(set: CardSet) -> Self {
            let egui = egui::Context::default();
            ui::install_fonts(&egui);
            let state = client::State { steam_id: 7, ..Default::default() };
            let mut bench = Self { profile: Profile::new(Default::default()), state, egui, time: 0.0, sent: Vec::new(), actions: Vec::new() };
            bench.go("7/cards/440");
            bench.frame(vec![]);
            bench.hear_set(set);
            bench
        }

        fn go(&mut self, to: &str) {
            extensions::Extension::on_navigate(&mut self.profile, "profile", Some(to));
        }

        fn with(&mut self, f: impl FnOnce(&mut Profile, &Theme, &mut Ctx)) {
            let t = Theme { widget_style: ui::WidgetStyle::Steam, ..Theme::nevko() };
            let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
            let client = client::Client::from_sender(tx);
            let (local, mut registry) = (local::LocalState::default(), extensions::Registry::default());
            f(&mut self.profile, &t, &mut Ctx::new(&self.state, &local, &t, 1.0, &client, &mut registry, &mut self.actions));
            self.sent.extend(std::iter::from_fn(|| rx.try_recv().ok()));
        }

        /// A frame of the page: the texts with where they are, and the rectangles.
        fn frame(&mut self, events: Vec<egui::Event>) -> (Vec<(Rect, String)>, Vec<(Rect, Color32)>) {
            self.time += 0.1;
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(976.0, 1400.0))), time: Some(self.time), events, ..Default::default() };
            let egui = self.egui.clone();
            let mut out = egui::FullOutput::default();
            self.with(|profile, t, ctx| {
                t.apply(&egui);
                out = egui.run_ui(input, |ui| assert!(profile.steam_badges(ui, t, ctx, 7, "Name", true, profile.section)));
            });
            out.textures_delta.clear();
            let (mut texts, mut rects) = (Vec::new(), Vec::new());
            fn walk(shape: &Shape, texts: &mut Vec<(Rect, String)>, rects: &mut Vec<(Rect, Color32)>) {
                match shape {
                    Shape::Text(t) => texts.push((t.visual_bounding_rect(), t.galley.job.text.clone())),
                    Shape::Rect(r) => rects.push((r.rect, r.fill)),
                    Shape::Vec(all) => all.iter().for_each(|s| walk(s, texts, rects)),
                    _ => {}
                }
            }
            out.shapes.iter().for_each(|s| walk(&s.shape, &mut texts, &mut rects));
            (texts, rects)
        }

        fn click(&mut self, at: egui::Pos2) {
            let press = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
            for events in [vec![egui::Event::PointerMoved(at)], vec![press(true)], vec![press(false)]] {
                self.frame(events);
            }
        }

        fn hear(&mut self, event: client::Event) {
            self.state.apply(&event);
            self.with(|profile, _, ctx| profile.steam_badges_event(&event, ctx));
        }

        fn hear_set(&mut self, set: CardSet) {
            self.hear(client::Event::CardSet { steam_id: 7, app_id: 440, foil: false, result: Ok(set) });
        }

        /// The buttons of the page are half a second old.
        fn settle(&mut self) -> Vec<(Rect, String)> {
            self.frame(vec![]);
            self.time += 0.5;
            self.frame(vec![]).0
        }

        fn asked(&self, what: fn(&Command) -> bool) -> usize {
            self.sent.iter().filter(|c| what(c)).count()
        }

        fn crafts(&self) -> usize {
            self.asked(|c| matches!(c, Command::CraftBadge { .. }))
        }
    }

    fn set() -> CardSet {
        let card = |name: &str, count| Card { name: name.into(), count, series: "1 of 2".into(), ..Default::default() };
        CardSet {
            title: "Team Badge".into(),
            cards: vec![card("Scout", 2), card("Spy", 0)],
            craft: vec![model::Craft { label: "Craft Badge".into(), series: 1, levels: 1 }],
            ..Default::default()
        }
    }

    fn at(texts: &[(Rect, String)], text: &str) -> Rect {
        texts.iter().find(|t| t.1 == text).unwrap_or_else(|| panic!("no {text:?} in {texts:?}")).0
    }

    #[test]
    fn cards_stand_233_apart_and_the_missing_one_leads_to_the_market() {
        let mut bench = Bench::new(set());
        bench.frame(vec![]);
        let (texts, rects) = bench.frame(vec![]);
        // `web::cut` lays the names out at the left edge of their cards.
        let names: Vec<f32> = texts.iter().filter(|t| t.1 == "1 of 2").map(|t| t.0.left()).collect();
        assert!((names[1] - names[0] - STEP.x).abs() < 1.0, "{names:?}");
        assert!(rects.iter().any(|r| r.0.width() == WIDE && r.1 == hex(0x1d1e1f)));
        assert_eq!(texts.iter().filter(|t| t.1 == "View in Community Market").count(), 1);
        bench.click(at(&texts, "View in Community Market").center());
        assert!(matches!(&bench.actions[..], [extensions::Action::Navigate { page, arg: Some(arg) }] if page == "market" && arg == "search/753/Spy"), "{:?}", bench.actions);
        assert_eq!(bench.crafts(), 0);
    }

    #[test]
    fn steam_sorts_the_badges_and_turns_their_pages() {
        let mut bench = Bench::new(set());
        bench.go("7/badges");
        let badge = |title: &str| Badge { title: title.into(), ..Default::default() };
        let badges = model::Badges { items: vec![badge("Zebra"), badge("Ant")], page: 1, pages: 3, showing: "Showing 1-150 of 400 badges".into(), ..Default::default() };
        bench.hear(client::Event::Badges { steam_id: 7, order: BadgeOrder::Completed, page: 1, result: Ok(badges) });
        bench.frame(vec![]);
        let (texts, _) = bench.frame(vec![]);
        assert_eq!(texts.iter().filter(|t| t.1 == "Showing 1-150 of 400 badges").count(), 2);
        bench.sent.clear();
        bench.click(at(&texts, "Rarity").center());
        bench.click(at(&texts, "2").center());
        let asked: Vec<_> = bench.sent.iter().filter_map(|c| if let Command::LoadBadges { order, page, .. } = c { Some((*order, *page)) } else { None }).collect();
        assert_eq!(asked, [(BadgeOrder::Rarity, 1), (BadgeOrder::Completed, 2)]);

        // The page that is wanted shows here. The profile goes on with the first one.
        let part = |title: &str, order, page| client::Event::Badges { steam_id: 7, order, page, result: Ok(model::Badges { items: vec![badge(title)], order, page, pages: 3, ..Default::default() }) };
        let shown = |bench: &mut Bench, title: &str| bench.frame(vec![]).0.iter().any(|t| t.1 == title);
        bench.hear(part("Rare", BadgeOrder::Rarity, 1));
        assert!(shown(&mut bench, "Zebra") && !shown(&mut bench, "Rare"), "another page was asked for since");
        bench.hear(part("Late", BadgeOrder::Completed, 2));
        assert!(shown(&mut bench, "Late") && !shown(&mut bench, "Zebra"));
        assert_eq!(bench.state.badges.get(&7).unwrap().as_ref().unwrap().items.len(), 2);
        bench.go("7/cards/440");
        bench.frame(vec![]);
        bench.go("7/badges");
        assert!(shown(&mut bench, "Late"), "back from a badge");
        let texts = bench.frame(vec![]).0;
        bench.click(at(&texts, "Completed").center());
        assert!(shown(&mut bench, "Zebra"));
    }

    #[test]
    fn the_cards_are_read_again_each_time_their_page_opens() {
        let mut bench = Bench::new(set());
        for visit in 1..4 {
            bench.settle();
            assert_eq!(bench.asked(|c| matches!(c, Command::LoadCardSet { .. })), visit);
            bench.go("7/badges");
            bench.frame(vec![]);
            bench.go("7/cards/440");
        }
        // The set from before shows meanwhile. Its button does nothing.
        let texts = bench.settle();
        bench.click(at(&texts, "Craft Badge").center());
        assert_eq!(bench.crafts(), 0);
        bench.hear_set(set());
        bench.click(at(&texts, "Craft Badge").center());
        assert_eq!(bench.crafts(), 1);
    }

    #[test]
    fn a_date_with_its_hour_and_the_name_of_a_strange_game_are_shown() {
        let badge = CardBadge { name: "Alien".into(), level: "Niveau 1, 100 XP".into(), unlocked: "Débloqué le 24 févr. 2016 à 21h59".into(), icon: None };
        let mut bench = Bench::new(CardSet { badge: Some(badge.clone()), game: "XCOM 2".into(), ..set() });
        bench.frame(vec![]);
        let (texts, _) = bench.frame(vec![]);
        at(&texts, "XCOM 2");
        // Two lines of 14, whole and inside the box of 82.
        let date = at(&texts, &badge.unlocked);
        assert!(date.height() > 14.0 && date.bottom() < at(&texts, "Alien").top() + 82.0 - 14.0, "{date:?}");
        bench.go("7/badges");
        let row = Badge { title: "Badge XCOM 2".into(), unlocked: badge.unlocked.clone(), ..Default::default() };
        bench.hear(client::Event::Badges { steam_id: 7, order: BadgeOrder::Completed, page: 1, result: Ok(model::Badges { items: vec![row], ..Default::default() }) });
        bench.frame(vec![]);
        assert!(at(&bench.frame(vec![]).0, &badge.unlocked).height() > 14.0);
    }

    #[test]
    fn one_click_crafts_once_and_the_page_is_read_again() {
        let mut bench = Bench::new(set());
        let button = at(&bench.frame(vec![]).0, "Craft Badge").center();
        // The second click of a double click on what led here.
        bench.click(button);
        assert_eq!(bench.crafts(), 0);
        bench.settle();
        bench.click(button);
        bench.click(button);
        assert_eq!(bench.crafts(), 1, "{:?}", bench.sent);
        // An answer for another set is not ours.
        bench.hear(client::Event::BadgeCrafted { app_id: 440, foil: true, result: Err(Miss::Refused(0)) });
        assert!(bench.profile.badges.crafting.as_ref().unwrap().done.is_none());
        bench.sent.clear();
        bench.hear(client::Event::BadgeCrafted { app_id: 440, foil: false, result: Ok(Crafted { name: "Mercenary".into(), xp: "100".into(), level: Some(8), ..Default::default() }) });
        // The cards still turn.
        assert!(!bench.frame(vec![]).0.iter().any(|t| t.1 == "Mercenary"));
        bench.time += 9.0;
        bench.frame(vec![]);
        let (texts, _) = bench.frame(vec![]);
        assert!(texts.iter().any(|t| t.1 == "Mercenary") && texts.iter().any(|t| t.1 == "Level 8 achieved"));
        bench.click(at(&texts, "Close").center());
        assert!(bench.profile.badges.crafting.is_none());
        bench.frame(vec![]);
        assert_eq!((bench.asked(read), bench.crafts()), (2, 0));
    }

    /// The list and the page of the set are read.
    fn read(c: &Command) -> bool {
        matches!(c, Command::LoadBadges { steam_id: 7, .. } | Command::LoadCardSet { app_id: 440, foil: false, .. })
    }

    #[test]
    fn a_lost_answer_is_told_and_not_sent_again() {
        for time_out in [true, false] {
            let mut bench = Bench::new(set());
            let button = at(&bench.settle(), "Craft Badge").center();
            bench.click(button);
            assert_eq!(bench.crafts(), 1);
            bench.sent.clear();
            if time_out {
                bench.time += LONGEST;
            } else {
                bench.hear(client::Event::BadgeCrafted { app_id: 440, foil: false, result: Err(Miss::Unknown) });
            }
            bench.frame(vec![]);
            let (texts, _) = bench.frame(vec![]);
            assert!(texts.iter().any(|t| t.1.starts_with("Steam didn't answer, so the badge may have been crafted")));
            // The text sends the user to the page behind it: that is read at once, and
            // the one from before can't craft.
            assert_eq!(bench.asked(read), 2, "{:?}", bench.sent);
            bench.click(at(&texts, "Close").center());
            bench.click(button);
            assert_eq!(bench.crafts(), 0);
            bench.hear_set(set());
            bench.click(button);
            assert_eq!((bench.crafts(), bench.asked(read)), (1, 2));
        }
    }
}
