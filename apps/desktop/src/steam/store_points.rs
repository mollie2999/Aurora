//! The Points Shop in the Steam interface: a child module of
//! `builtin::store::points`, which asks for the items. The front has a row of
//! each kind, a kind has a page of its own. An item opens the box where it is
//! bought.

use super::{Load, Shared, Shelf, Store, class};
use crate::steam::web_parts as parts;
use crate::steam::web_style as web;
use egui::{Align, Color32, CornerRadius, Rect, Sense, Shape, Stroke, Ui, Vec2, pos2, vec2};
use extensions::Ctx;
use i18n::t;
use std::sync::Arc;
use store::points::{RewardItem, RewardPage};
use ui::steam_style::{self as s, hex};
use ui::{Theme, widgets as w};

#[path = "store_points_box.rs"]
mod question;

/// The column at the left, and where the rows begin.
const SIDE: f32 = 266.5;
const LEFT: f32 = 296.5;
/// Text of this shop, and the blue of what is chosen.
const TEXT: Color32 = hex(0xc5cbd8);
const BLUE: Color32 = hex(0x1999ff);
const CARD: Vec2 = Vec2::new(168.0, 256.0);
const BUNDLE: Vec2 = Vec2::new(524.0, 256.0);
/// The items of a bundle, and its game.
type Contents = (Vec<RewardItem>, Option<store::query::QueryItem>);

/// The rows of the front: what is asked for with the kinds of each.
fn rows() -> [(u32, &'static str, &'static str); 9] {
    [
        (class::BACKGROUND, t!("Profile backgrounds"), t!("Give your profile a background of its own.")),
        (class::STARTUP_MOVIE, t!("Startup movies"), t!("Choose what plays when Steam Deck or Big Picture starts.")),
        (class::PROFILE, t!("Game profiles"), t!("A whole profile in the style of a game.")),
        (class::AVATAR, t!("Animated avatars"), t!("Move with your picture.")),
        (class::AVATAR_FRAME, t!("Avatar frames"), t!("Put a frame around your picture.")),
        (class::MINI_BACKGROUND, t!("Mini-profile backgrounds"), t!("Shown when friends point at your name.")),
        (class::STICKER, t!("Animated stickers"), t!("Send them in a chat.")),
        (class::EMOTICON, t!("Emoticons"), t!("Use them in chats, in comments and on your profile.")),
        (class::KEYBOARD, t!("Keyboards"), t!("A new look for the keyboard on the screen.")),
    ]
}

/// The list at the left, in Steam's order.
fn menu() -> [(&'static str, Vec<(Shelf, &'static str)>); 4] {
    [
        (t!("Featured"), vec![(Shelf::Featured, t!("Featured")), (Shelf::YourGames, t!("Items from your games")), (Shelf::Kind(class::BUNDLE), t!("Bundles|points"))]),
        (t!("Interface"), vec![(Shelf::Kind(class::KEYBOARD), t!("Keyboards")), (Shelf::Kind(class::STARTUP_MOVIE), t!("Startup movies"))]),
        (
            t!("Profile"),
            vec![
                (Shelf::Kind(class::AVATAR), t!("Animated avatars")),
                (Shelf::Kind(class::AVATAR_FRAME), t!("Avatar frames")),
                (Shelf::Kind(class::BACKGROUND), t!("Backgrounds")),
                (Shelf::Kind(class::MINI_BACKGROUND), t!("Mini-profile backgrounds")),
                (Shelf::Kind(class::PROFILE), t!("Game profiles")),
            ],
        ),
        (
            t!("Chat"),
            vec![(Shelf::Kind(class::STICKER), t!("Animated stickers")), (Shelf::Kind(class::CHAT_EFFECT), t!("Chat effects")), (Shelf::Kind(class::EMOTICON), t!("Emoticons"))],
        ),
    ]
}

/// The first items of each kind, for the front.
#[derive(Default)]
pub(super) struct Front {
    rows: Vec<Shared<Arc<RewardPage>>>,
    /// The first card of each row.
    at: [usize; 9],
    /// The item that is being bought.
    asked: Option<question::Asked>,
    /// The free item of a sale, once Steam was asked about it, and when that was.
    gift: Option<client::once::Gift>,
    gift_asked: u64,
    /// The account that all this is about.
    me: model::SteamId,
    /// The games whose items the page has asked for, to mark what is owned.
    looked: std::collections::HashSet<model::AppId>,
    bundles: std::collections::HashMap<u64, Shared<Arc<Contents>>>,
}

impl Front {
    pub(super) fn opened(&mut self) {
        self.looked.clear();
    }

    /// Ask what the account has of these games, once while the page is open.
    fn look(&mut self, ctx: &Ctx, apps: impl IntoIterator<Item = model::AppId>) {
        let apps: Vec<_> = apps.into_iter().filter(|app| ctx.state.steam_id != 0 && self.looked.insert(*app)).collect();
        if !apps.is_empty() {
            ctx.send(client::Command::LoadOwnedItems { apps });
        }
    }
}

fn ready<T>(slot: &Shared<Arc<T>>) -> Option<Result<Arc<T>, String>> {
    match &*slot.lock().unwrap() {
        Load::Loading => None,
        Load::Ready(p) => Some(Ok(p.clone())),
        Load::Failed(e) => Some(Err(e.clone())),
    }
}

impl Store {
    pub(in super::super) fn steam_points(&mut self, ui: &mut Ui, t: &Theme, ctx: &mut Ctx) {
        ui.spacing_mut().item_spacing = Vec2::ZERO;
        let from = ui.cursor().min;
        let wide = ui.available_width();
        // Blue light at the top, the dark ground below.
        ui.painter().rect_filled(ui.clip_rect().with_min_y(from.y), CornerRadius::ZERO, hex(0x161a1f));
        let sky = Rect::from_min_size(from, vec2(wide, 1200.0));
        ui.painter().add(s::shaded(sky, 16, 16, 0.0, |at| {
            let (x, y) = ((at.x - sky.center().x) / (wide * 0.64), (at.y - from.y - 150.0) / 1024.0);
            w::mix(hex(0x213d68), hex(0x161a1f), (x * x + y * y).sqrt().min(1.0))
        }));
        self.points.front.me = ctx.state.steam_id;
        if !self.points.balance_asked && ctx.state.steam_id != 0 {
            self.points.balance_asked = true;
            ctx.send(client::Command::LoadPointsBalance);
        }
        self.points_head(ui, ctx);
        let top = from.y + 234.0;
        self.points_menu(ui, pos2(from.x, from.y + 188.0));
        let main = Rect::from_min_max(pos2(from.x + LEFT, top + 20.0), pos2(from.x + wide - 12.0, f32::INFINITY));
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(main));
        child.spacing_mut().item_spacing = Vec2::ZERO;
        let picked = if self.points.shelf == Shelf::Featured {
            let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
            self.ask_gift(ctx, now);
            if self.points_gift(&mut child, t, now) {
                let free = RewardItem { name: t!("Free Item").into(), class: class::STICKER, ..Default::default() };
                self.ask_points(ctx, &free, true);
            }
            self.points_front(&mut child, t, ctx)
        } else {
            self.points_shelf(&mut child, t, ctx)
        };
        if let Some(item) = picked {
            self.ask_points(ctx, &item, false);
        }
        self.points_box(ui, t, ctx);
        let bottom = child.min_rect().bottom().max(from.y + 900.0);
        ui.allocate_rect(Rect::from_min_max(from, pos2(from.x + wide, bottom)), Sense::hover());
    }

    /// The name of the shop and what it is for; the points of the account.
    fn points_head(&mut self, ui: &mut Ui, ctx: &Ctx) {
        let from = ui.cursor().min;
        let wide = ui.available_width();
        let p = ui.painter().clone();
        let x = from.x + (wide * 0.4825).min(604.0);
        // Steam has drawings of its own at the left. Three items stand there, of
        // kinds that have a picture Aurora can read.
        let shown = |i: &&RewardItem| !i.image.is_empty() && (video::avif::supported() || !i.image.ends_with(".avif"));
        let items = self.points.front.rows.iter().filter_map(|r| ready(r)?.ok()).filter_map(|p| p.items.iter().find(shown).cloned()).take(3);
        for (i, item) in items.enumerate() {
            let slot = Rect::from_center_size(pos2(x - 238.0 + 88.0 * i as f32, from.y + 112.0), Vec2::splat(80.0));
            w::paint_contain(ui, slot, &item.image, egui::Align2::CENTER_CENTER);
        }
        let shade = |text: &str, size: f32, y: f32, color: Color32| s::galley(&p, pos2(x, from.y + y), Align::Min, web::cut(&p, text, w::font_bold(size), color, wide - (x - from.x) - 20.0), color);
        shade(&t!("Points Shop|steam").to_uppercase(), 32.0, 69.0, hex(0xa3c4ea));
        shade(t!("Buy games to earn points"), 16.0, 104.0, hex(0xb4cfee));
        shade(t!("Personalize your Steam presence with Points Shop items"), 16.0, 127.0, hex(0xa3c4ea));
        let label = t!("How do points work|button");
        let button = Rect::from_min_size(pos2(x, from.y + 148.5), vec2(p.layout_no_wrap(label.to_owned(), w::font(12.0), TEXT).size().x + 20.0, 31.0));
        let resp = web::spot(ui, "points-how", button, label);
        let k = web::over(ui, &resp);
        p.rect_filled(button, CornerRadius::same(3), hex(0x78a9e2).gamma_multiply(0.8 * k));
        parts::frame(&p, button, hex(0x78a9e2), 3);
        s::line(&p, button.center(), Align::Center, label, w::font(12.0), w::mix(hex(0x78a9e2), Color32::WHITE, k));
        if resp.clicked() {
            crate::links::open_http("https://store.steampowered.com/points/howitworks");
        }
        if let Some(points) = ctx.state.points_balance {
            let text = t!("Your balance: {n}", n = web::count(points));
            s::line(&p, pos2(button.right() + 16.0, button.center().y), Align::Min, &text, w::font_medium(14.0), hex(0xd7e9f1));
        }
        ui.add_space(188.0);
    }

    /// The column with every kind of item.
    fn points_menu(&mut self, ui: &mut Ui, min: egui::Pos2) {
        let menu = menu();
        let high = menu.iter().map(|(_, e)| 46.0 + 29.0 * e.len() as f32).sum::<f32>() + 52.0;
        let rect = Rect::from_min_size(min, vec2(SIDE, high.round()));
        let p = ui.painter().clone();
        p.rect_filled(rect, CornerRadius::same(2), hex(0x20232e));
        let mut y = min.y;
        for (title, entries) in menu {
            s::line(&p, pos2(min.x + 20.0, y + 30.0), Align::Min, &title.to_uppercase(), w::font_bold(14.0), BLUE);
            y += 41.0;
            for (shelf, label) in entries {
                let row = Rect::from_min_size(pos2(min.x, y), vec2(SIDE, 29.0));
                let resp = web::spot(ui, ("points", label), row, label);
                let on = self.points.shelf == shelf;
                let k = web::over(ui, &resp);
                p.rect_filled(row, CornerRadius::ZERO, Color32::from_white_alpha((12.0 * k) as u8));
                s::line(&p, pos2(min.x + 30.0, row.center().y), Align::Min, label, w::font(12.0), if on { Color32::WHITE } else { w::mix(TEXT, Color32::WHITE, k) });
                if resp.clicked() {
                    self.points.shelf = shelf;
                }
                y += 29.0;
            }
            y += 5.0;
        }
        if web::link_at(ui, "points-faq", pos2(min.x + 30.0, y + 26.0), t!("How do points work?"), w::font(12.0), TEXT).clicked() {
            crate::links::open_http("https://store.steampowered.com/points/howitworks");
        }
    }

    /// The sticker of the day, while a sale gives one away. True: it is to be taken.
    fn points_gift(&mut self, ui: &mut Ui, t: &Theme, now: u64) -> bool {
        let Some(gift) = self.points.front.gift.as_ref().filter(|g| g.ready || g.next > now) else { return false };
        let (all, _) = ui.allocate_exact_size(vec2(ui.available_width(), CARD.y + 40.0), Sense::hover());
        let p = ui.painter().clone();
        w::gradient_rounded(&p, all, hex(0x35588c), hex(0x233a5e), true, CornerRadius::same(5));
        let left = all.left() + 30.0;
        let room = all.width() - CARD.x - 80.0;
        let words = |size: f32| p.layout_no_wrap(t!("Claim your free sticker!").to_owned(), w::font(size), Color32::WHITE);
        let title = [42.0, 34.0, 26.0].into_iter().map(words).find(|t| t.size().x <= room).unwrap_or_else(|| web::cut(&p, t!("Claim your free sticker!"), w::font(26.0), Color32::WHITE, room));
        let mut y = s::galley(&p, pos2(left, all.center().y - 14.0), Align::Min, title, Color32::WHITE).bottom();
        if !gift.ready {
            let wait = gift.next - now;
            let words = format!("{} {:02}:{:02}:{:02}", t!("Next Sticker In"), wait / 3600, wait / 60 % 60, wait % 60);
            y = s::line(&p, pos2(left, y + 20.0), Align::Min, &words, w::font_medium(20.0), Color32::WHITE).bottom();
            ui.ctx().request_repaint_after(std::time::Duration::from_secs(1));
        }
        if web::link_at(ui, "points-rules", pos2(left, y + 18.0), t!("Giveaway Rules"), w::font(13.0), TEXT.gamma_multiply(0.7)).clicked() {
            crate::links::open_http("https://store.steampowered.com/points/giveawayrules");
        }
        let place = Rect::from_min_size(pos2(all.right() - CARD.x - 20.0, all.top() + 20.0), CARD);
        let ready = gift.ready;
        let shown = gift.item.clone().filter(|_| !ready).unwrap_or_else(|| RewardItem { name: t!("Random Sticker").into(), class: class::STICKER, ..Default::default() });
        let clicked = card(ui, t, "points-gift", place, &shown, Some(if ready { t!("Free") } else { t!("Claimed|points") }), false);
        ui.add_space(24.0);
        clicked && ready
    }

    /// A row of each kind with arrows, as Steam's front has them under its
    /// events. Returns the item that was clicked.
    fn points_front(&mut self, ui: &mut Ui, t: &Theme, ctx: &Ctx) -> Option<RewardItem> {
        if self.points.front.rows.is_empty() {
            for (kind, ..) in rows() {
                let api = self.api.clone();
                let slot = self.fetch(async move { api.reward_items(&[kind], &[], None, 15).await.map(Arc::new) });
                self.points.front.rows.push(slot);
            }
        }
        let mut open = None;
        let pages: Vec<_> = self.points.front.rows.iter().map(ready).collect();
        if let Some(Some(Err(e))) = pages.iter().find(|p| matches!(p, Some(Err(_)))).filter(|_| pages.iter().all(|p| matches!(p, Some(Err(_))))) {
            web::paragraph(ui, t!("The Points Shop didn't load"), w::font_bold(18.0), 28.0, TEXT, 0);
            web::paragraph(ui, &i18n::tr_dyn(e), w::font(13.0), 20.0, web::GREY, 0);
            ui.add_space(12.0);
            if web::button(ui, t!("Try again"), web::Look::Tint).clicked() {
                self.points.front.rows.clear();
            }
            return None;
        }
        self.points.front.look(ctx, pages.iter().flatten().flatten().flat_map(|p| p.items.iter().map(|i| i.app_id)));
        let mut picked = None;
        for (i, ((kind, title, under), page)) in rows().into_iter().zip(pages).enumerate() {
            let page = match page {
                Some(Ok(page)) if !page.items.is_empty() => page,
                Some(_) => continue,
                None => {
                    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 341.0), Sense::hover());
                    for c in 0..((rect.width() + 10.0) / (CARD.x + 10.0)) as usize {
                        w::skeleton(ui, t, Rect::from_min_size(rect.min + vec2(178.0 * c as f32, 69.0), CARD), CornerRadius::same(5));
                    }
                    continue;
                }
            };
            let (head, _) = ui.allocate_exact_size(vec2(ui.available_width(), 69.0), Sense::hover());
            let p = ui.painter().clone();
            let y = head.top() + 16.0;
            let name = s::capitals(&p, title, w::font_bold(13.5), 1.0, TEXT);
            let end = s::galley(&p, pos2(head.left(), y), Align::Min, name, TEXT).right();
            if see_all(ui, i, pos2(end + 8.0, y), page.total) {
                open = Some(Shelf::Kind(kind));
            }
            let count = p.layout_no_wrap(t!("See all ({n})", n = web::count(page.total)), w::font(12.0), TEXT).size().x + 14.0;
            let arrows = head.right() - 46.0;
            p.hline(end + 16.0 + count..=arrows - 10.0, y, Stroke::new(1.0, hex(0x5b6266)));
            s::galley(&p, pos2(head.left(), head.top() + 45.0), Align::Min, web::cut(&p, under, s::font_light(13.0), TEXT, head.width()), TEXT);
            // Whole cards only.
            let fit = ((ui.available_width() + 10.0) / (CARD.x + 10.0)).floor().max(1.0) as usize;
            let last = page.items.len().saturating_sub(fit);
            let at = &mut self.points.front.at[i];
            *at = (*at).min(last);
            for (forward, x) in [(false, arrows + 8.0), (true, arrows + 34.0)] {
                let on = if forward { *at < last } else { *at > 0 };
                let resp = web::spot(ui, ("points-step", i, forward), Rect::from_center_size(pos2(x, y), vec2(24.0, 30.0)), if forward { t!("Next") } else { t!("Previous") });
                let sign = |v: f32| x + if forward { v } else { -v };
                p.add(Shape::line(vec![pos2(sign(-4.0), y - 10.0), pos2(sign(5.0), y), pos2(sign(-4.0), y + 10.0)], Stroke::new(2.0, Color32::WHITE.gamma_multiply(if on { 1.0 } else { 0.35 }))));
                if resp.clicked() && on {
                    *at = if forward { (*at + fit).min(last) } else { at.saturating_sub(fit) };
                }
            }
            let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), CARD.y + 52.0), Sense::hover());
            if ui.is_rect_visible(line) {
                for (c, item) in page.items.iter().skip(*at).take(fit).enumerate() {
                    if card(ui, t, ("points-row", i, c), Rect::from_min_size(line.min + vec2(178.0 * c as f32, 0.0), CARD), item, None, question::owns(ctx.state, item)) {
                        picked = Some(item.clone());
                    }
                }
            }
        }
        if let Some(shelf) = open {
            self.points.shelf = shelf;
        }
        picked
    }

    /// One kind, or the items of one or all of the account's games. Returns the
    /// item that was clicked.
    fn points_shelf(&mut self, ui: &mut Ui, t: &Theme, ctx: &mut Ctx) -> Option<RewardItem> {
        let nothing = self.points_load(ctx);
        let title = match self.points.shelf {
            Shelf::Game(id) => ctx.state.app_name(id).map(str::to_owned).unwrap_or_default(),
            shelf => menu().iter().flat_map(|m| m.1.iter()).find(|e| e.0 == shelf).map_or("", |e| e.1).to_owned(),
        };
        let pages: Vec<_> = self.points.pages.iter().map(ready).collect();
        let total = pages.iter().find_map(|p| p.as_ref()?.as_ref().ok()).map_or(0, |p| p.total);
        let (head, _) = ui.allocate_exact_size(vec2(ui.available_width(), 69.0), Sense::hover());
        s::line(ui.painter(), pos2(head.left(), head.top() + 22.0), Align::Min, &title, w::font_bold(28.0), TEXT);
        if total > 0 {
            s::line(ui.painter(), pos2(head.left(), head.top() + 51.0), Align::Min, &t!("{n} items", n = web::count(total)), s::font_light(13.0), TEXT);
        }
        let items: Vec<&RewardItem> = pages.iter().filter_map(|p| p.as_ref()?.as_ref().ok()).flat_map(|p| p.items.iter()).collect();
        let why = match pages.first() {
            _ if nothing => Some(t!("Sign in to browse Points Shop items from games you own.").to_owned()),
            Some(Some(Err(e))) => Some(i18n::tr_dyn(e)),
            Some(Some(Ok(_))) if items.is_empty() => Some(t!("Steam has no items of this kind right now.").to_owned()),
            _ => None,
        };
        if let Some(why) = why {
            web::paragraph(ui, &why, w::font(14.0), 22.0, web::GREY, 0);
            ui.add_space(12.0);
            if !nothing && web::button(ui, t!("Try again"), web::Look::Tint).clicked() {
                self.points.key = None;
            }
            return None;
        }
        self.points.front.look(ctx, items.iter().map(|i| i.app_id));
        let mut picked = None;
        // The cards of bundles are wider than the others.
        let (room, mut x) = (ui.available_width() + 10.0, f32::INFINITY);
        let mut rows: Vec<Vec<(f32, &RewardItem)>> = Vec::new();
        for item in items {
            let wide = if item.bundle.is_some() { BUNDLE.x } else { CARD.x } + 10.0;
            if x + wide > room {
                rows.push(Vec::new());
                x = 0.0;
            }
            rows.last_mut().unwrap().push((x, item));
            x += wide;
        }
        for (r, row) in rows.into_iter().enumerate() {
            let under = if row.iter().any(|(_, item)| item.bundle.is_some()) { 42.0 } else { 10.0 };
            let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), CARD.y + under), Sense::hover());
            if !ui.is_rect_visible(line.expand(200.0)) {
                continue;
            }
            for (x, item) in row {
                let (id, at) = (("points-item", r, x as i32), line.min + vec2(x, 0.0));
                let clicked = if item.bundle.is_some() {
                    let contents = self.points_bundle(ctx, item);
                    bundle_card(ui, id, Rect::from_min_size(at, BUNDLE), item, contents.as_deref(), ctx.state)
                } else {
                    card(ui, t, id, Rect::from_min_size(at, CARD), item, None, question::owns(ctx.state, item))
                };
                if clicked {
                    picked = Some(item.clone());
                }
            }
        }
        match pages.last() {
            Some(None) => w::loading(ui, t, t!("Loading…")),
            // The next ones come as the end comes near.
            Some(Some(Ok(p))) if p.next.is_some() && ui.cursor().top() < ui.clip_rect().bottom() + 400.0 => self.points_more(p.next.clone()),
            _ => {}
        }
        picked
    }

    /// What is in a bundle. It is asked for when its card is first seen.
    fn points_bundle(&mut self, ctx: &Ctx, item: &RewardItem) -> Option<Arc<Contents>> {
        if !self.points.front.bundles.contains_key(&item.defid) {
            let (api, ids, app) = (self.api.clone(), item.items.clone(), item.app_id);
            let slot = self.fetch(async move {
                let mut parts = api.rewards_by_id(&ids).await?;
                parts.sort_by_key(|p| p.in_bundle());
                Ok(Arc::new((parts, api.items(&[app]).await?.into_iter().next())))
            });
            self.points.front.bundles.insert(item.defid, slot);
        }
        let contents = ready(&self.points.front.bundles[&item.defid])?.ok()?;
        // Some of its items can be from other games.
        self.points.front.look(ctx, contents.0.iter().map(|p| p.app_id));
        Some(contents)
    }
}

/// A bundle: five of its items in a fan, how many it has, and its price without
/// what the account owns. True when it was clicked.
fn bundle_card(ui: &Ui, id: impl std::hash::Hash + std::fmt::Debug, rect: Rect, item: &RewardItem, contents: Option<&Contents>, state: &client::State) -> bool {
    let has = |p: &&RewardItem| question::owns(state, p);
    let (parts, game) = contents.map_or((&[][..], None), |c| (&c.0[..], c.1.as_ref()));
    let title = if !item.name.is_empty() { item.name.clone() } else { t!("{game} Complete Item Bundle", game = game.map_or("", |g| &g.name)) };
    let title = format!("{title} ({})", item.items.len());
    let resp = web::spot(ui, id, rect, &title);
    let k = web::over(ui, &resp);
    let p = ui.painter();
    w::gradient_rounded(p, rect, w::mix(hex(0x1e3658), hex(0x27466f), k), w::mix(hex(0x243c67), hex(0x2e4c80), k), true, CornerRadius::same(3));
    // What is still missing comes first.
    let shown: Vec<&RewardItem> = parts.iter().filter(|p| !has(p)).chain(parts.iter().filter(has)).take(5).collect();
    let (count, middle) = (shown.len() as f32, (shown.len() as f32 - 1.0) / 2.0);
    for (i, part) in shown.into_iter().enumerate() {
        let side = if middle > 0.0 { (i as f32 - middle) / middle } else { 0.0 };
        let at = rect.min + vec2(77.0 + i as f32 * (435.0 / count).min(90.0) + (5.0 - count) * 45.0, 81.0 + 30.0 * side * side);
        let turn = egui::emath::Rot2::from_angle(0.42 * side);
        let corners = [(-57.0, -57.0), (57.0, -57.0), (57.0, 57.0), (-57.0, 57.0)].map(|(x, y)| at + turn * vec2(x, y));
        p.add(Shape::convex_polygon(corners.into(), hex(0x1a386a), Stroke::new(1.0, Color32::from_black_alpha(40))));
        let picture = egui::Image::new(part.in_use()).show_loading_spinner(false);
        if let Some(size) = picture.load_and_calc_size(ui, Vec2::splat(72.0)) {
            picture.rotate(0.42 * side, Vec2::splat(0.5)).paint_at(ui, Rect::from_center_size(at, size * (72.0 / size.max_elem())));
        } else if part.in_use().ends_with(".avif") {
            // A startup movie, for which it takes ffmpeg.
            s::play_glyph(p, Rect::from_center_size(at, Vec2::splat(28.0)), hex(0x5f87b0));
        }
        if has(&part) {
            question::owned_sign(p, Rect::from_center_size(at + turn * vec2(-43.0, 43.0), Vec2::splat(16.0)), hex(0x1a386a));
        }
    }
    if let Some(icon) = game.and_then(|g| g.icon.as_ref()) {
        w::paint_cover(ui, Rect::from_min_size(rect.min + vec2(10.0, 10.0), Vec2::splat(24.0)), icon, CornerRadius::ZERO);
    }
    let foot = rect.with_min_y(rect.bottom() - 52.0);
    w::gradient_rounded(p, foot, hex(0x183257), hex(0x192d49), true, CornerRadius { nw: 0, ne: 0, sw: 3, se: 3 });
    let y = foot.center().y;
    let missing: Vec<&RewardItem> = parts.iter().filter(|p| !has(p)).collect();
    let mut x = foot.right() - 12.0;
    if !parts.is_empty() && missing.is_empty() {
        x = s::line(p, pos2(x, y), Align::Max, &t!("Already Owned").to_uppercase(), w::font_bold(12.0), hex(0xa4d007)).left() - 10.0;
    } else if !parts.is_empty() {
        let percent = item.bundle.unwrap_or_default();
        x = s::line(p, pos2(x, y), Align::Max, &web::count(RewardItem::bundle_cost(percent, missing)), w::font(14.0), hex(0xd7e9f1)).left() - 13.0;
        question::coin(p, pos2(x, y), 9.0);
        let words = p.layout_no_wrap(format!("-{percent}%"), w::font(14.0), hex(0xa4d007));
        let sign = Rect::from_min_max(pos2(x - 29.0 - words.size().x, y - 14.0), pos2(x - 17.0, y + 14.0));
        p.rect_filled(sign, CornerRadius::ZERO, hex(0x4c6b22));
        s::galley(p, sign.center(), Align::Center, words, hex(0xa4d007));
        x = sign.left() - 8.0;
    }
    let format = egui::TextFormat { extra_letter_spacing: 0.7, ..egui::TextFormat::simple(s::font_light(14.0), TEXT) };
    let name = s::cut_job(p, egui::text::LayoutJob::single_section(title.to_uppercase(), format), x - foot.left() - 12.0);
    s::galley(p, pos2(foot.left() + 12.0, y), Align::Min, name, TEXT);
    resp.clicked()
}

/// Steam's word for the kind of an item.
fn kind_word(item: &RewardItem) -> &'static str {
    match item.class {
        _ if item.bundle.is_some() => t!("Item Bundle"),
        class::AVATAR => t!("Animated Avatar|steam"),
        class::AVATAR_FRAME => t!("Avatar Frame|steam"),
        class::BACKGROUND => t!("Profile Background|steam"),
        class::MINI_BACKGROUND => t!("Mini-Profile Background|steam"),
        class::PROFILE if item.items.is_empty() => t!("Special Profile|steam"),
        class::PROFILE => t!("Game Profile|steam"),
        class::STICKER => t!("Animated Sticker|steam"),
        class::CHAT_EFFECT => t!("Chat Effect|steam"),
        class::EMOTICON => t!("Emoticon|steam"),
        class::KEYBOARD => t!("Steam Deck Keyboard|steam"),
        class::STARTUP_MOVIE => t!("Steam Startup Movie|steam"),
        _ => t!("Item"),
    }
}

/// The grey button "See all (92)" beside the name of a row.
fn see_all(ui: &Ui, i: usize, at: egui::Pos2, total: u64) -> bool {
    let label = t!("See all ({n})", n = web::count(total));
    let text = ui.painter().layout_no_wrap(label.clone(), s::font_light(12.0), Color32::PLACEHOLDER);
    let rect = Rect::from_min_size(pos2(at.x, at.y - 11.0), vec2(text.size().x + 14.0, 22.0));
    let resp = web::spot(ui, ("points-all", i), rect, &label);
    ui.painter().rect_filled(rect, CornerRadius::same(3), w::mix(hex(0x474e58), hex(0x67707b), web::over(ui, &resp)));
    s::galley(ui.painter(), rect.center(), Align::Center, text, TEXT);
    resp.clicked()
}

/// An item: its picture, name, kind and what it costs, or `instead` of the
/// price. An `owned` one has a sign, and its price is faint. True when it was clicked.
fn card(ui: &mut Ui, t: &Theme, id: impl std::hash::Hash + std::fmt::Debug, rect: Rect, item: &RewardItem, instead: Option<&str>, owned: bool) -> bool {
    // Steam names the bundles it has made itself after their game, which the box does.
    let title = if item.name.is_empty() { t!("Item Bundle") } else { &item.name };
    let resp = web::spot(ui, id, rect, title);
    let k = web::over(ui, &resp);
    let p = ui.painter().clone();
    p.rect_filled(rect, CornerRadius::same(5), w::mix(hex(0x233a5e), hex(0x35588c), k).gamma_multiply(0.8));
    let picture = Rect::from_min_size(rect.min, vec2(CARD.x, 173.5));
    p.add(s::shaded(picture.shrink(1.0), 6, 6, 0.0, |at| {
        let v = ((at.x - picture.left()) / picture.width() + (at.y - picture.top()) / picture.height()) / 2.0;
        hex(0x527deb).gamma_multiply(0.3 * ((v - 0.5) * 2.0).max(0.0))
    }));
    // What covers the whole picture on a profile covers the card too.
    let full = matches!(item.class, class::PROFILE | class::STARTUP_MOVIE | class::KEYBOARD);
    let inner = if full { picture } else { Rect::from_center_size(picture.center(), Vec2::splat(if item.class == class::EMOTICON { 54.0 } else { 118.0 })) };
    if item.image.is_empty() {
        s::line(&p, inner.center(), Align::Center, "?", w::font_bold(80.0), BLUE);
    }
    // Under the pointer it moves.
    let moves = k > 0.0 && item.in_use() != item.image && w::paint_cover_animated(ui, inner, item.in_use(), CornerRadius::ZERO, 20.0);
    let shown = moves || item.image.is_empty() || if full { w::paint_cover(ui, inner, &item.image, CornerRadius { nw: 5, ne: 5, sw: 0, se: 0 }) } else { w::paint_contain(ui, inner, &item.image, egui::Align2::CENTER_CENTER) };
    // The pictures of startup movies are AV1 files, which Aurora reads with ffmpeg only.
    if !shown && item.image.ends_with(".avif") {
        s::play_glyph(&p, Rect::from_center_size(picture.center(), Vec2::splat(34.0)), hex(0x5f87b0));
    } else if !shown && !item.image.is_empty() {
        w::skeleton(ui, t, inner, CornerRadius::same(2));
    }
    let left = rect.left() + 12.0;
    let y = picture.bottom();
    let name = s::cut_job(&p, egui::text::LayoutJob::single_section(title.to_uppercase(), egui::TextFormat { extra_letter_spacing: 1.0, ..egui::TextFormat::simple(w::font_medium(10.5), TEXT) }), CARD.x - 24.0);
    s::galley(&p, pos2(left, y + 17.5), Align::Min, name, TEXT);
    // A small sign for its kind.
    let sign = Rect::from_center_size(pos2(left + 8.0, y + 38.5), vec2(15.0, 11.0));
    parts::frame(&p, sign, hex(0x8f98a0), 1);
    p.rect_filled(sign.shrink(3.0), CornerRadius::ZERO, hex(0x5b6677));
    let kind = s::cut_job(&p, egui::text::LayoutJob::single_section(kind_word(item).to_owned(), egui::TextFormat { extra_letter_spacing: 1.0, ..egui::TextFormat::simple(w::font(9.5), TEXT) }), CARD.x - 46.0);
    s::galley(&p, pos2(left + 22.0, y + 38.5), Align::Min, kind, TEXT);
    let price = instead.map(str::to_owned).or_else(|| item.bundle.map(|percent| format!("-{percent}%"))).unwrap_or_else(|| web::count(item.cost));
    let y = rect.bottom() - 15.0;
    let mut p = p;
    if owned {
        question::owned_sign(&p, Rect::from_center_size(pos2(left + 8.0, y), Vec2::splat(16.0)), hex(0x233a5e));
        p.multiply_opacity(0.3);
    }
    let cost = s::line(&p, pos2(rect.right() - 8.0, y), Align::Max, &price, w::font(12.0), hex(0xd7e9f1));
    if instead.is_none() {
        question::coin(&p, pos2(cost.left() - 11.0, y), 7.5);
    }
    let resp = if item.description.is_empty() { resp } else { resp.on_hover_text(&item.description) };
    resp.clicked()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_kind_of_the_front_has_an_entry_at_the_left() {
        let kinds: Vec<Shelf> = menu().into_iter().flat_map(|m| m.1).map(|e| e.0).collect();
        for (kind, ..) in rows() {
            assert!(kinds.contains(&Shelf::Kind(kind)), "{kind}");
        }
        assert_eq!(rows().len(), Front::default().at.len());
    }

    #[test]
    fn a_bundle_shows_no_price_once_all_of_it_is_there() {
        let part = |item_type| RewardItem { app_id: 440, item_type, cost: 1000, ..Default::default() };
        let bundle = RewardItem { app_id: 440, items: vec![1, 2, 3], bundle: Some(10), ..Default::default() };
        let contents = (vec![part(1), part(2), part(3)], None);
        let rect = Rect::from_min_size(pos2(10.0, 10.0), BUNDLE);
        let less = |own: &[u32], contents: Option<&Contents>| {
            let mut state = client::State::default();
            state.owned_items.insert(440, own.iter().map(|i| (*i, 1)).collect());
            let found = web::painted(|ui| _ = bundle_card(ui, "bundle", rect, &bundle, contents, &state));
            found.iter().find(|f| f.1 == hex(0x4c6b22)).map(|f| f.0)
        };
        assert!(less(&[1], Some(&contents)).is_some_and(|sign| rect.contains_rect(sign) && sign.center().y == rect.bottom() - 26.0));
        assert_eq!(less(&[1, 2, 3], Some(&contents)), None);
        assert_eq!(less(&[], None), None, "still loading");
    }

    #[test]
    fn an_item_is_a_card_of_168_by_256() {
        let item = RewardItem { name: "Snow".into(), cost: 1000, class: class::EMOTICON, ..Default::default() };
        let rect = Rect::from_min_size(pos2(10.0, 10.0), CARD);
        let found = web::painted(|ui| {
            card(ui, &Theme::nevko(), "item", rect, &item, None, false);
        });
        assert!(found.iter().any(|f| f.0 == rect && f.1 != Color32::TRANSPARENT));
    }

    #[test]
    fn what_is_owned_has_a_sign_and_a_faint_price() {
        let item = RewardItem { name: "Snow".into(), app_id: 440, item_type: 9, cost: 1000, class: class::EMOTICON, ..Default::default() };
        let mut state = client::State::default();
        let card = |state: &client::State| {
            let egui = egui::Context::default();
            ::ui::install_fonts(&egui);
            let mut out = egui.run_ui(Default::default(), |ui| _ = super::card(ui, &Theme::nevko(), "item", Rect::from_min_size(pos2(10.0, 10.0), CARD), &item, None, question::owns(state, &item)));
            out.textures_delta.clear();
            let circles: Vec<_> = out.shapes.iter().filter_map(|s| if let Shape::Circle(c) = s.shape { Some(c) } else { None }).collect();
            let sign = circles.iter().any(|c| c.fill == question::GREEN && c.radius == 8.0 && c.center == pos2(30.0, 251.0));
            (sign, circles.iter().find(|c| c.radius == 7.5).unwrap().fill.a())
        };
        assert_eq!(card(&state), (false, 255));
        state.owned_items.insert(440, [(9, 1)].into());
        assert_eq!(card(&state), (true, 77));
    }
}
