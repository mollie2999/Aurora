//! Buying in the Points Shop: Steam's question with the item, its price and the
//! points, then what can be done with it. A click on the price sends one request.
//! After a lost answer Steam is asked what the account has before anything can be
//! bought again.

use super::*;
use crate::steam::glyphs;
use client::Command;
use client::once::{Miss, Order};
use egui::{Frame, Margin, Response, Shadow, UiBuilder};
use model::AppId;

/// Text of the box, and of what stands back in it.
const BODY: Color32 = hex(0xb3b4cd);
const SMALL: Color32 = hex(0x69707c);
/// Grey of the drawings that show where an item is seen.
const WALL: Color32 = hex(0x373c42);
const DARK: Color32 = hex(0x24272c);
const BAR: Color32 = hex(0x4a4f59);
pub(super) const GREEN: Color32 = hex(0x5b7e0f);
/// The client waits 30 seconds for each of the three answers. This is for a
/// connection that went away with the request.
const LONGEST: f64 = 100.0;
/// Steam's results that its own page has words for.
const PRICE_CHANGED: i32 = 11;
/// Seconds between two questions about the free item, for a computer whose clock
/// is ahead of Steam's: the time of the next one has come here and not there.
const GIFT_AGAIN: u64 = 300;

/// What was sent and has no answer yet.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Sent {
    /// Points, or the wish for the free item.
    Buy,
    Equip,
    /// What the account has.
    Look,
}

/// What Steam has to tell before anything is sold. What it told before the box
/// opened can be old: a game that was bought brings points, and a purchase whose
/// answer was lost can have brought the item.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Wait {
    Points,
    /// The games whose emoticons and backgrounds may be bought.
    Games,
    /// The items of this game that the account has.
    Items(AppId),
}

/// The item that the box is about.
pub(super) struct Asked {
    item: RewardItem,
    /// The items of a bundle, or those that come with a game profile.
    parts: Option<Shared<Vec<RewardItem>>>,
    /// The game it comes from, when it isn't in the library.
    game: Option<Shared<Vec<store::query::QueryItem>>>,
    /// The free item of a sale. Steam says which one it was once it is taken.
    free: bool,
    sent: Option<(Sent, f64)>,
    error: Option<String>,
    /// Steam hasn't said what the account has: nothing is sold until it does.
    unsure: bool,
    /// The price is another one now, and it is on its way.
    stale: bool,
    reload: Option<Shared<Vec<RewardItem>>>,
    bought: bool,
    equipped: bool,
    /// The games whose items were asked for.
    apps: Vec<AppId>,
    /// What was asked for and isn't there yet, and whether an answer was lost.
    waits: Vec<Wait>,
    failed: bool,
}

/// What the box shows, worked out in each frame from what Steam has said.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Step {
    Loading,
    Buy,
    /// The free item of a sale.
    Take,
    Unsure,
    /// Only for those who own its game.
    NeedGame,
    /// So many points are missing.
    TooFew(u64),
    NewPrice,
    Own,
    Equipped,
}

impl Asked {
    pub(super) fn new(item: RewardItem, free: bool) -> Self {
        Self { item, parts: None, game: None, free, sent: None, error: None, unsure: false, stale: false, reload: None, bought: false, equipped: false, apps: Vec::new(), waits: Vec::new(), failed: false }
    }

    /// Ask Steam what the account has.
    fn look(&mut self, ctx: &Ctx) {
        ctx.send(Command::LoadPointsBalance);
        ctx.send(Command::LoadRewardApps);
        self.waits = vec![Wait::Points, Wait::Games];
        let apps = std::mem::take(&mut self.apps);
        self.look_for(ctx, apps);
    }

    fn look_for(&mut self, ctx: &Ctx, apps: Vec<AppId>) {
        self.waits.extend(apps.iter().map(|app| Wait::Items(*app)));
        self.apps.extend(&apps);
        ctx.send(Command::LoadOwnedItems { apps });
    }

    /// An answer to [`Self::look`]. With the last one it is known what can be sold.
    fn heard(&mut self, event: &client::Event) {
        use client::Event::{OwnedItems, PointsBalance, RewardApps};
        let before = self.waits.len();
        let ok = match event {
            PointsBalance(result) => {
                self.waits.retain(|w| *w != Wait::Points);
                result.is_ok()
            }
            RewardApps(result) => {
                self.waits.retain(|w| *w != Wait::Games);
                result.is_ok()
            }
            OwnedItems { apps, result } => {
                self.waits.retain(|w| !matches!(w, Wait::Items(app) if apps.contains(app)));
                result.is_ok()
            }
            _ => return,
        };
        if self.waits.len() == before {
            return;
        }
        self.failed |= !ok;
        if !self.waits.is_empty() {
            return;
        }
        self.unsure = std::mem::take(&mut self.failed);
        if self.sent.take_if(|s| s.0 == Sent::Look).is_some() && !self.unsure && self.error.is_some() {
            // Without an error nothing was bought before: this was the first look.
            self.error = Some(words_for(Miss::Nothing));
        }
    }

    /// The loaded items of a bundle, or of a game profile.
    fn contents(&self) -> Option<Vec<RewardItem>> {
        match &*self.parts.as_ref()?.lock().unwrap() {
            Load::Ready(parts) if !parts.is_empty() => Some(parts.clone()),
            _ => None,
        }
    }

    /// Steam didn't describe them.
    fn lost_contents(&self) -> bool {
        self.parts.as_ref().is_some_and(|p| match &*p.lock().unwrap() {
            Load::Loading => false,
            Load::Ready(parts) => parts.is_empty(),
            Load::Failed(_) => true,
        })
    }

    /// The name and the icon of the item's game.
    fn game(&self, state: &client::State) -> (Option<String>, Option<String>) {
        let id = self.item.app_id;
        if let Some(name) = state.app_name(id) {
            let icon = state.apps.as_ref().and_then(|a| a.get(&id)?.icon.as_deref());
            return (Some(name.to_owned()), icon.map(|hash| model::art::icon(id, hash)));
        }
        match self.game.as_ref().map(|g| g.lock().unwrap()).as_deref() {
            Some(Load::Ready(games)) => games.first().map_or((None, None), |g| (Some(g.name.clone()), g.icon.clone())),
            _ => (None, None),
        }
    }

    fn step(&self, state: &client::State) -> Step {
        if self.equipped || in_use(state, &self.item) {
            return Step::Equipped;
        }
        if self.free {
            return if self.unsure { Step::Unsure } else { Step::Take };
        }
        let owned = owned(state, self.item.app_id, self.item.item_type);
        let parts = self.contents();
        if self.bought || self.item.bundle.is_none() && owned == Some(true) {
            return Step::Own;
        }
        if self.unsure {
            return Step::Unsure;
        }
        if self.stale {
            return Step::NewPrice;
        }
        let known = self.waits.is_empty() && match self.item.bundle {
            None => owned.is_some(),
            Some(_) => parts.as_ref().is_some_and(|parts| parts.iter().all(|p| self::owned(state, p.app_id, p.item_type).is_some())),
        };
        let (Some(points), true) = (state.points_balance, known) else { return Step::Loading };
        if self.item.bundle.is_some() && self.missing(state).is_empty() {
            return Step::Own;
        }
        // Emoticons and still backgrounds are for those who play the game.
        let of_game = self.item.class == class::EMOTICON || self.item.class == class::BACKGROUND && !self.item.animated || self.item.bundle.is_some();
        match &state.reward_apps {
            None if of_game => return Step::Loading,
            Some(apps) if of_game && !apps.contains(&self.item.app_id) => return Step::NeedGame,
            _ => {}
        }
        match self.cost(state).saturating_sub(points) {
            0 => Step::Buy,
            more => Step::TooFew(more),
        }
    }

    /// The items of a bundle that the account doesn't have.
    fn missing(&self, state: &client::State) -> Vec<RewardItem> {
        self.contents().unwrap_or_default().into_iter().filter(|p| owned(state, p.app_id, p.item_type) != Some(true)).collect()
    }

    fn cost(&self, state: &client::State) -> u64 {
        match self.item.bundle {
            Some(discount) => RewardItem::bundle_cost(discount, &self.missing(state)),
            None => self.item.cost,
        }
    }

    fn order(&self, state: &client::State) -> Order {
        let gives = match self.item.bundle {
            Some(_) => self.missing(state).iter().map(|p| (p.app_id, p.item_type)).collect(),
            None => vec![(self.item.app_id, self.item.item_type)],
        };
        Order { defid: self.item.defid, cost: self.cost(state), gives }
    }

    fn event(&mut self, event: &client::Event) {
        use client::Event::{Gift, RewardBought, RewardEquipped};
        self.heard(event);
        let waits = self.sent.map(|s| s.0);
        match event {
            RewardBought { defid, result } if *defid == self.item.defid && waits == Some(Sent::Buy) => {
                self.sent = None;
                self.error = result.err().map(words_for);
                self.bought = result.is_ok();
                self.stale = *result == Err(Miss::Refused(PRICE_CHANGED));
                self.unsure = *result == Err(Miss::Unknown);
            }
            Gift { taken: true, result } if self.free && waits == Some(Sent::Buy) => {
                self.sent = None;
                match result {
                    Ok(client::once::Gift { item: Some(item), .. }) => {
                        self.item = item.clone();
                        (self.free, self.bought, self.error) = (false, true, None);
                    }
                    Err(Miss::Refused(10)) => self.error = Some(t!("Steam's servers are busy. Try again in a minute.").into()),
                    other => {
                        let why = other.as_ref().err().copied().unwrap_or(Miss::Unknown);
                        self.error = Some(words_for(why));
                        self.unsure = why == Miss::Unknown;
                    }
                }
            }
            // The second look after a lost answer.
            Gift { taken: false, result } if self.free && waits == Some(Sent::Look) => {
                self.sent = None;
                match result {
                    Ok(gift) => {
                        self.unsure = false;
                        self.error = gift.ready.then(|| words_for(Miss::Nothing));
                        if let Some(item) = gift.item.clone().filter(|_| !gift.ready) {
                            self.item = item;
                            (self.free, self.bought) = (false, true);
                        }
                    }
                    Err(_) => self.unsure = true,
                }
            }
            RewardEquipped { result, .. } if waits == Some(Sent::Equip) => {
                self.sent = None;
                self.equipped = result.is_ok();
                self.error = result.is_err().then(|| words_for(Miss::Refused(0)));
            }
            _ => {}
        }
    }
}

/// Whether the account has an item of a game. `None`: Steam hasn't said.
fn owned(state: &client::State, app: AppId, item: u32) -> Option<bool> {
    Some(state.owned_items.get(&app)?.contains_key(&item))
}

pub(super) fn owns(state: &client::State, item: &RewardItem) -> bool {
    owned(state, item.app_id, item.item_type) == Some(true)
}

/// Whether the profile shows this item already, told by the file of its picture.
fn in_use(state: &client::State, item: &RewardItem) -> bool {
    let Some(profile) = state.profiles.get(&state.steam_id) else { return false };
    let shown = match item.class {
        class::BACKGROUND => &profile.background,
        class::MINI_BACKGROUND => &profile.mini_background,
        class::AVATAR_FRAME => &profile.avatar_frame,
        class::AVATAR => &profile.animated_avatar,
        _ => return false,
    };
    let file = |url: &str| url.rsplit('/').next().unwrap_or_default().to_owned();
    shown.as_deref().is_some_and(|url| [&item.small, &item.image].into_iter().any(|own| !own.is_empty() && file(own) == file(url)))
}

/// Why nothing was bought.
fn words_for(why: Miss) -> String {
    match why {
        Miss::Refused(15) => t!("Your account has restrictions that keep it from buying this item."),
        Miss::Refused(24) => t!("This item needs its game on your account, played for at least two hours."),
        Miss::Refused(107) => t!("You don't have enough points for this item."),
        Miss::Refused(29) => t!("You have this item already."),
        Miss::Refused(26) => t!("The items of this game are no longer sold."),
        Miss::Refused(PRICE_CHANGED) => t!("The price of this item has changed."),
        Miss::Refused(_) => return t!("Steam couldn't do this now. Try again later, or ask {support}.", support = t!("Steam Support")),
        Miss::Nothing => t!("Steam didn't answer. The item isn't among yours, so nothing was bought."),
        Miss::Unknown => t!("Steam didn't answer, so the item may be yours all the same. Look at what you own before you spend points on it again."),
    }
    .into()
}

/// What an item is for, before it is bought.
fn about(item: &RewardItem) -> &'static str {
    match item.class {
        _ if item.bundle.is_some() => t!("Several items for less. What you own already is not charged."),
        class::STICKER => t!("An animated sticker for Steam Chat and for the item showcase of your profile."),
        class::BACKGROUND => t!("A background for your profile. Everybody who opens your profile sees it once you use it."),
        class::EMOTICON => t!("An emoticon for Steam Chat, to say how you feel without words."),
        class::MINI_BACKGROUND => t!("A background for your mini profile, which opens when somebody points at your avatar."),
        class::AVATAR_FRAME => t!("A frame around your avatar: on your profile, in the community, on your mini profile, and for your friends in the list and the chat while you are online."),
        class::AVATAR => t!("An animated avatar. It moves on your profile and your mini profile, and for a moment when your status changes or you write in Steam Chat."),
        class::KEYBOARD => t!("A theme for the keyboard on the screen of Steam Deck."),
        class::STARTUP_MOVIE => t!("A movie that plays when your Steam Deck or Big Picture starts, once you have chosen it."),
        class::CHAT_EFFECT => t!("An effect for Steam Chat that everybody in the channel sees."),
        class::PROFILE if item.items.is_empty() => t!("A seasonal profile for 30 days: an animated frame, two backgrounds and a color theme."),
        class::PROFILE => t!("A whole profile in the style of a game, with items and a theme that are not sold one by one. Everything but the avatar is used as soon as you activate it."),
        _ => "",
    }
}

/// How to use it, once it is there.
fn how_to_use(item: &RewardItem) -> &'static str {
    match item.class {
        _ if item.bundle.is_some() => t!("All the items of this bundle are yours."),
        class::STICKER | class::EMOTICON | class::CHAT_EFFECT => t!("You find it in the emoticon picker of the chat."),
        class::AVATAR => t!("You can use it now, or later from the page where you edit your profile. It takes the place of your avatar."),
        class::KEYBOARD => t!("You can use it now, or choose it on your Steam Deck under Settings > Keyboard."),
        class::STARTUP_MOVIE => t!("Choose it under Settings > Customization, on your Steam Deck or in Big Picture."),
        class::PROFILE if item.items.is_empty() => t!("You can activate it now, or switch it on and off where you edit your profile."),
        class::PROFILE => t!("The profile is yours. Everything but the avatar is used as soon as you activate it."),
        _ => t!("You can use it now, or later from the page where you edit your profile."),
    }
}

fn now_used(item: &RewardItem) -> String {
    let name = &item.name;
    match item.class {
        class::AVATAR => t!("{name} is your avatar now.", name = name),
        class::AVATAR_FRAME => t!("{name} is your avatar frame now.", name = name),
        class::BACKGROUND => t!("{name} is your profile background now.", name = name),
        class::MINI_BACKGROUND => t!("{name} is your mini profile background now.", name = name),
        class::KEYBOARD => t!("{name} is your keyboard on Steam Deck now.", name = name),
        _ => t!("The profile is active now.").into(),
    }
}

/// The width of what the box holds, and the height of the picture in it.
fn size_of(item: &RewardItem) -> (f32, f32) {
    match item.class {
        _ if item.bundle.is_some() => (700.0, 0.0),
        class::BACKGROUND => (716.0, 295.0),
        class::STICKER | class::EMOTICON | class::CHAT_EFFECT => (600.0, 425.0),
        class::AVATAR | class::AVATAR_FRAME => (598.0, 450.0),
        class::MINI_BACKGROUND => (420.0, 403.0),
        class::PROFILE => (700.0, 250.0),
        _ => (720.0, 250.0),
    }
}

/// The signs of Steam Points: a coin with a rim.
pub(super) fn coin(p: &egui::Painter, center: egui::Pos2, radius: f32) {
    p.circle_filled(center, radius, hex(0x8fb4d8));
    p.circle_filled(center, radius * 0.73, hex(0xc3d9ee));
    p.circle_filled(center, radius * 0.33, hex(0x5f87b0));
}

/// The sign of an item that the account has.
pub(super) fn owned_sign(p: &egui::Painter, rect: Rect, tick: Color32) {
    p.circle_filled(rect.center(), rect.width() / 2.0, GREEN);
    s::tick(p, rect.shrink(rect.width() / 4.0), (rect.width() / 11.0).max(1.8), tick, 1.0);
}

/// The three kinds of buttons at the end of the box.
#[derive(Clone, Copy, PartialEq)]
enum Look {
    Blue,
    Green,
    Grey,
}

/// A button of 46 points with its right edge at `x`, which moves on to the next
/// place. `points` puts a coin before the words.
fn act(ui: &Ui, x: &mut f32, y: f32, label: &str, look: Look, points: bool) -> Response {
    let font = s::font_light(18.0);
    let words = ui.painter().layout_no_wrap(label.to_owned(), font.clone(), Color32::PLACEHOLDER).size().x;
    let sign = if points { 26.0 } else { 0.0 };
    let wide = (words + sign + if look == Look::Grey { 36.0 } else { 40.0 }).max(100.0).round();
    let rect = Rect::from_min_size(pos2(*x - wide, y), vec2(wide, 46.0));
    *x = rect.left() - 12.0;
    let resp = web::spot(ui, ("points-act", label), rect, label);
    let k = web::over(ui, &resp);
    let p = ui.painter();
    match look {
        Look::Grey => _ = p.rect_filled(rect, CornerRadius::same(2), w::mix(s::MENU, hex(0x464d58), k)),
        Look::Blue => s::sliding(p, rect, hex(0x47bfff), hex(0x1a44c2), 0.25 * (1.0 - k), CornerRadius::same(3)),
        Look::Green => s::sliding(p, rect, hex(0x8ac329), hex(0x4a7a16), 0.25 * (1.0 - k), CornerRadius::same(2)),
    }
    let left = rect.center().x - (words + sign) / 2.0;
    if points {
        coin(p, pos2(left + 9.0, rect.center().y), 9.0);
    }
    s::line(p, pos2(left + sign, rect.center().y), Align::Min, label, font, w::mix(hex(0xefeaea), Color32::WHITE, k));
    s::focus(ui, &resp, rect, 3);
    resp
}

fn bars(p: &egui::Painter, from: egui::Pos2, all: &[(f32, f32, f32, f32)], color: Color32) {
    for (x, y, w, h) in all {
        p.rect_filled(Rect::from_min_size(from + vec2(*x, *y), vec2(*w, *h)), CornerRadius::same(2), color);
    }
}

/// Where the item is seen: on a profile, in a chat, on the card of a person. The
/// drawings around it are Aurora's own.
fn preview(ui: &Ui, t: &Theme, ctx: &Ctx, rect: Rect, item: &RewardItem) {
    let p = ui.painter_at(rect.expand(30.0));
    let from = rect.min;
    let show = |place: Rect, url: &str| {
        if !url.is_empty() && !w::paint_cover_animated(ui, place, url, CornerRadius::ZERO, 20.0) {
            w::skeleton(ui, t, place, CornerRadius::ZERO);
        }
    };
    let at = |x: f32, y: f32, w: f32, h: f32| Rect::from_min_size(from + vec2(x, y), vec2(w, h));
    let me = model::art::avatar_full(ctx.state.persona(ctx.state.steam_id).avatar_hash.as_deref());
    match item.class {
        class::BACKGROUND => {
            // It hangs over into the space before the words.
            show(at(96.0, 23.0, 524.0, 295.0), &item.image);
            p.rect_filled(at(105.0, 1.0, 508.0, 21.0), CornerRadius::ZERO, DARK);
            p.rect_filled(at(242.0, 22.0, 234.0, 273.0), CornerRadius::ZERO, WALL);
            bars(&p, from, &[(250.0, 34.0, 43.0, 43.0), (405.0, 48.0, 65.0, 22.0), (250.0, 96.0, 148.0, 62.0), (250.0, 165.0, 148.0, 118.0), (405.0, 74.0, 65.0, 183.0)], DARK);
            bars(&p, from, &[(304.0, 38.0, 41.0, 8.0), (304.0, 52.0, 59.0, 4.0), (404.0, 34.0, 26.0, 8.0), (260.0, 115.0, 22.0, 22.0), (296.0, 115.0, 22.0, 22.0), (331.0, 115.0, 22.0, 22.0), (366.0, 115.0, 22.0, 22.0), (257.0, 183.0, 63.0, 22.0), (328.0, 183.0, 63.0, 22.0), (257.0, 213.0, 63.0, 22.0), (328.0, 213.0, 63.0, 22.0)], BAR);
        }
        class::AVATAR | class::AVATAR_FRAME => {
            // Around a frame Steam's drawing is narrower. The pictures stay as they are.
            let narrow = if item.class == class::AVATAR_FRAME { 0.945 } else { 1.0 };
            let place = at;
            let at = |x: f32, y: f32, w: f32, h: f32| place(287.5 + (x - 287.5) * narrow, y, w * narrow, h);
            let bars = |all: &[(f32, f32, f32, f32)], color| all.iter().for_each(|b| _ = p.rect_filled(at(b.0, b.1, b.2, b.3), CornerRadius::same(2), color));
            p.rect_filled(at(44.0, 6.0, 487.0, 383.0), CornerRadius::ZERO, WALL);
            p.rect_filled(at(44.0, 6.0, 487.0, 23.0), CornerRadius::ZERO, DARK);
            bars(&[(229.0, 71.0, 102.0, 19.0), (229.0, 103.0, 147.0, 10.0), (229.0, 120.0, 147.0, 10.0), (90.0, 206.0, 90.0, 12.0)], BAR);
            let card = at(178.0, 197.0, 377.0, 249.0);
            p.rect_filled(card, CornerRadius::ZERO, WALL);
            p.rect_filled(at(178.0, 272.0, 377.0, 63.0), CornerRadius::ZERO, hex(0x17191c));
            p.rect_stroke(card, CornerRadius::ZERO, Stroke::new(1.0, hex(0x202226)), egui::StrokeKind::Inside);
            bars(&[(300.0, 236.0, 90.0, 21.0), (304.0, 285.0, 90.0, 8.0), (304.0, 303.0, 207.0, 8.0), (304.0, 320.0, 86.0, 8.0), (260.0, 354.0, 207.0, 8.0), (260.0, 374.0, 86.0, 8.0), (260.0, 399.0, 207.0, 8.0), (260.0, 415.0, 86.0, 8.0)], BAR);
            for place in [place(65.0, 51.0, 134.0, 134.0), place(210.0, 208.0, 77.0, 77.0)] {
                if item.class == class::AVATAR {
                    show(place, &item.small);
                } else {
                    show(place, &me);
                    show(Rect::from_center_size(place.center(), place.size() * 1.2), &item.small);
                }
            }
        }
        class::STICKER | class::EMOTICON | class::CHAT_EFFECT => {
            let chat = at(89.0, 9.0, 409.0, 305.0);
            p.rect_filled(at(89.0, 314.0, 414.0, 101.0), CornerRadius::ZERO, hex(0x373c42));
            p.rect_filled(at(99.0, 322.0, 396.0, 85.0), CornerRadius::ZERO, hex(0x23282e));
            p.rect_filled(chat, CornerRadius::ZERO, hex(0x262b31));
            bars(&p, chat.min, &[(74.0, 41.0, 169.0, 13.0), (74.0, 109.0, 100.0, 14.0)], hex(0x4f555c));
            bars(&p, chat.min, &[(74.0, 59.0, 175.0, 6.0), (74.0, 68.0, 147.0, 6.0), (396.0, 65.0, 8.0, 90.0)], hex(0x353a40));
            for y in [20.0, 93.0] {
                let person = Rect::from_min_size(chat.min + vec2(15.0, y), Vec2::splat(42.0));
                p.rect_filled(person, CornerRadius::same(8), hex(0x31353b));
                glyphs::paint(ui, person.shrink(6.0), glyphs::PERSON, hex(0x434950));
            }
            p.vline(from.x + 118.0, from.y + 329.0..=from.y + 379.0, Stroke::new(2.0, hex(0x9e9e9e)));
            p.rect_filled(at(341.0, 329.0, 71.0, 72.0), CornerRadius::ZERO, hex(0x373c42));
            let smile = at(416.0, 328.0, 72.0, 72.0);
            p.rect_filled(smile, CornerRadius::ZERO, hex(0x4f555c));
            glyphs::paint(ui, smile.shrink(14.0), glyphs::SMILE, hex(0x616973));
            let sizes = match item.class {
                class::EMOTICON => vec![at(155.0, 259.0, 43.0, 43.0), at(207.0, 259.0, 43.0, 43.0), at(260.0, 259.0, 43.0, 43.0)],
                class::STICKER => vec![at(155.0, 153.0, 153.0, 153.0)],
                _ => vec![at(155.0, 160.0, 96.0, 96.0)],
            };
            if item.image.is_empty() {
                s::line(&p, sizes[0].center(), Align::Center, "?", w::font_bold(110.0), BLUE);
            }
            if item.class == class::STICKER {
                show(sizes[0], item.in_use());
            } else {
                sizes.into_iter().for_each(|place| _ = !item.image.is_empty() && w::paint_contain(ui, place, &item.image, egui::Align2::CENTER_CENTER));
            }
            p.rect_filled(at(398.0, 140.0, 121.0, 172.0), CornerRadius::ZERO, hex(0x212429));
            for i in 0..6 {
                let place = from + vec2(422.0 + 37.0 * (i % 3) as f32, 162.0 + 46.0 * (i / 3) as f32);
                p.circle_filled(place, 16.0, hex(0x32373c));
                if i == 0 && !item.image.is_empty() {
                    let small = if item.small.is_empty() || item.class == class::STICKER { &item.image } else { &item.small };
                    w::paint_contain(ui, Rect::from_center_size(place, Vec2::splat(22.0)), small, egui::Align2::CENTER_CENTER);
                }
            }
        }
        class::MINI_BACKGROUND => {
            p.rect_filled(at(18.0, 0.0, 347.0, 403.0), CornerRadius::ZERO, hex(0x1e2125));
            bars(&p, from, &[(31.0, 12.0, 176.0, 18.0), (54.0, 46.0, 26.0, 26.0), (89.0, 46.0, 57.0, 11.0), (89.0, 65.0, 171.0, 6.0), (89.0, 87.0, 57.0, 11.0)], WALL);
            // The card of the person lies over the edge of the list.
            let card = at(53.0, 100.0, 365.0, 251.0);
            show(card, &item.image);
            // Under the name the picture is blurred.
            const NAME: f32 = 76.0;
            let low = card.with_min_y(card.top() + NAME);
            if let Some(soft) = w::blurred_texture(ui, &item.image, card.size()) {
                let mut part = w::cover_uv(soft.size, card.size());
                part.min.y += part.height() * NAME / card.height();
                p.image(soft.id, low, part, Color32::WHITE);
            }
            p.rect_filled(low.with_max_y(low.top() + 64.0), CornerRadius::ZERO, Color32::from_black_alpha(130));
            p.rect_filled(low.with_min_y(low.top() + 64.0), CornerRadius::ZERO, Color32::from_black_alpha(70));
            let person = Rect::from_min_size(card.min + vec2(33.0, 13.0), Vec2::splat(74.0));
            p.rect_filled(person, CornerRadius::ZERO, hex(0x373c42));
            glyphs::paint(ui, person.shrink(6.0), glyphs::PERSON, hex(0x4f555c));
            bars(&p, card.min, &[(118.0, 39.0, 87.0, 22.0), (33.0, 98.0, 74.0, 26.0), (122.0, 89.0, 86.0, 8.0), (122.0, 107.0, 200.0, 8.0), (122.0, 124.0, 82.0, 8.0)], hex(0x4f555c));
            for y in [174.0, 217.0] {
                p.circle_filled(card.min + vec2(50.0, y), 17.0, hex(0x4f555c));
                bars(&p, card.min, &[(79.0, y - 14.0, 200.0, 8.0), (79.0, y + 5.0, 83.0, 8.0)], hex(0x4f555c));
            }
        }
        class::PROFILE => show(at(5.0, 0.0, 690.0, 250.0), &item.image),
        class::KEYBOARD => _ = w::paint_contain(ui, at(90.0, 0.0, 540.0, 250.0), &item.image, egui::Align2::CENTER_TOP),
        _ => {
            p.rect_filled(rect, CornerRadius::ZERO, Color32::BLACK);
            // Startup movies have AV1 pictures, for which it takes ffmpeg.
            if !w::paint_contain(ui, rect, &item.image, egui::Align2::CENTER_CENTER) {
                s::play_glyph(&p, Rect::from_center_size(rect.center(), Vec2::splat(46.0)), hex(0x5f87b0));
            }
        }
    }
}

impl Store {
    /// Whether a sale gives something away today: asked when the shop is first seen,
    /// and once the time of the next item has come.
    pub(super) fn ask_gift(&mut self, ctx: &Ctx, now: u64) {
        let front = &mut self.points.front;
        if front.gift.as_ref().is_none_or(|g| !g.ready && g.next != 0 && g.next <= now && now.abs_diff(front.gift_asked) >= GIFT_AGAIN) {
            (front.gift, front.gift_asked) = (Some(Default::default()), now);
            ctx.send(Command::LoadGift { language: i18n::language().steam_name().into() });
        }
    }

    /// Open the box for an item. `free`: the one a sale gives away.
    pub(super) fn ask_points(&mut self, ctx: &Ctx, item: &RewardItem, free: bool) {
        let mut asked = Asked::new(item.clone(), free);
        if !item.items.is_empty() {
            let (api, ids) = (self.api.clone(), item.items.clone());
            asked.parts = Some(self.fetch(async move { api.rewards_by_id(&ids).await }));
        }
        if item.app_id != 0 && ctx.state.app_name(item.app_id).is_none() {
            let (api, id) = (self.api.clone(), item.app_id);
            asked.game = Some(self.fetch(async move { api.items(&[id]).await }));
        }
        if !free {
            asked.apps = vec![item.app_id];
            asked.look(ctx);
        }
        self.points.front.asked = Some(asked);
    }

    /// An answer of Steam for the box, or about the free item.
    pub(in super::super::super) fn steam_points_event(&mut self, event: &client::Event, ctx: &Ctx) {
        let front = &mut self.points.front;
        match event {
            // The profile shows it from now on.
            client::Event::RewardEquipped { result: Ok(()), .. } => ctx.send(Command::LoadProfile { steam_id: ctx.state.steam_id }),
            // The same account signs in again after each break of the connection: a
            // purchase that was asked about stays on screen.
            client::Event::LoggedIn { steam_id, .. } if *steam_id != front.me => {
                (front.me, front.asked, front.gift) = (*steam_id, None, None);
                front.looked.clear();
            }
            client::Event::Gift { result: Ok(gift), .. } => front.gift = Some(gift.clone()),
            _ => {}
        }
        // The chat lists what the account has. It asks by itself when it never has.
        if matches!(event, client::Event::RewardBought { result: Ok(()), .. } | client::Event::Gift { taken: true, result: Ok(_) }) && ctx.state.emoticons.is_some() {
            ctx.send(Command::LoadEmoticons);
        }
        let front = &mut self.points.front;
        if let Some(asked) = &mut front.asked {
            asked.event(event);
        }
    }

    pub(super) fn points_box(&mut self, ui: &Ui, t: &Theme, ctx: &mut Ctx) {
        let Some(mut asked) = self.points.front.asked.take() else { return };
        let time = ui.input(|i| i.time);
        // The items of a bundle can come from other games.
        let more: Vec<AppId> = asked.contents().unwrap_or_default().iter().map(|p| p.app_id).filter(|a| !asked.apps.contains(a)).collect::<std::collections::BTreeSet<_>>().into_iter().collect();
        if !more.is_empty() && !asked.free {
            asked.look_for(ctx, more);
        }
        if let Some(slot) = asked.reload.take() {
            match &*slot.clone().lock().unwrap() {
                Load::Loading => asked.reload = Some(slot),
                Load::Ready(items) if let Some(item) = items.first() => {
                    asked.item = item.clone();
                    (asked.stale, asked.error) = (false, None);
                }
                _ => asked.error = Some(words_for(Miss::Refused(0))),
            }
        }
        if asked.sent.is_some_and(|(_, at)| time > at + LONGEST) {
            asked.sent = None;
            asked.unsure = true;
            asked.error = Some(words_for(Miss::Unknown));
        }
        // Without its items a bundle has no price.
        if asked.item.bundle.is_some() && asked.error.is_none() && asked.lost_contents() {
            asked.error = Some(words_for(Miss::Refused(0)));
        }
        let step = asked.step(ctx.state);
        let shadow = Shadow { offset: [0, 8], blur: 38, spread: 5, color: Color32::from_black_alpha(0xbf) };
        let frame = Frame::new().fill(hex(0x171c22)).inner_margin(Margin { left: 40, right: 40, top: 20, bottom: 20 }).shadow(shadow);
        let mut to_game = false;
        let modal = egui::Modal::new(egui::Id::unique("steam-points-box")).frame(frame).backdrop_color(Color32::from_black_alpha(204));
        let shown = modal.show(ui.ctx(), |ui| {
            let window = ui.ctx().content_rect().size();
            ui.set_width(size_of(&asked.item).0.min(window.x - 120.0));
            ui.spacing_mut().item_spacing = Vec2::ZERO;
            let ground = ui.painter().add(Shape::Noop);
            let from = ui.max_rect().left_top();
            // What it costs stands with the button, also where the rest has to be scrolled.
            let cost = points_box_cost(ui, ctx.state, &asked, step);
            let high: f32 = cost.iter().map(|(gap, text)| gap + text.size().y).sum();
            egui::ScrollArea::vertical().id_salt("points-box").max_height((window.y - 160.0 - high).max(80.0)).auto_shrink([false, true]).show(ui, |ui| to_game = self.points_box_text(ui, t, ctx, &asked, step));
            for (gap, text) in cost {
                ui.add_space(gap);
                let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), text.size().y), Sense::hover());
                resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, &text.job.text));
                ui.painter().galley(rect.min, text, BODY);
            }
            ui.add_space(30.0);
            let picked = self.points_box_buttons(ui, ctx, &mut asked, step, time);
            let all = Rect::from_min_max(from - vec2(40.0, 20.0), ui.min_rect().max + vec2(40.0, 20.0));
            let light = s::shaded(all, 12, 12, 0.0, |at| {
                let (x, y) = ((at.x - all.left() - 0.2 * all.width()) / all.width(), (at.y - all.top()) / 1000.0);
                w::mix(hex(0x182333), hex(0x171c22), (x * x + y * y).sqrt().min(1.0))
            });
            let line = s::shaded(Rect::from_min_size(all.min - vec2(0.0, 1.0), vec2(all.width(), 1.0)), 8, 1, 0.0, |at| if asked.error.is_some() { hex(0xc44848) } else { w::mix(hex(0x00ccff), hex(0x3366ff), (at.x - all.left()) / all.width()) });
            ui.painter().set(ground, Shape::Vec(vec![light.into(), line.into()]));
            picked
        });
        // What was sent keeps the box open until the answer is there.
        let closed = shown.inner || shown.should_close() && !matches!(asked.sent, Some((Sent::Buy, _)));
        if to_game && asked.sent.is_none() {
            self.open_points_game(asked.item.app_id);
        } else if !closed {
            self.points.front.asked = Some(asked);
        }
    }

    /// The name, the points, the picture and the words. True: the game was clicked.
    fn points_box_text(&self, ui: &mut Ui, t: &Theme, ctx: &mut Ctx, asked: &Asked, step: Step) -> bool {
        let mut to_game = false;
        let item = &asked.item;
        let p = ui.painter().clone();
        let points = ctx.state.points_balance;
        let side = if points.is_some() { 190.0 } else { 0.0 };
        let (game, game_icon) = asked.game(ctx.state);
        let name = if item.name.is_empty() { t!("{game} Complete Item Bundle", game = game.as_deref().unwrap_or_default()) } else { item.name.clone() };
        let title = egui::TextFormat { extra_letter_spacing: 2.4, ..egui::TextFormat::simple(s::font_light(24.0), TEXT) };
        let mut title = egui::text::LayoutJob::single_section(name.to_uppercase(), title);
        // Beside the points a long name goes on in a second line.
        title.wrap = egui::text::TextWrapping { max_width: ui.available_width() - side - 28.0, max_rows: 2, ..Default::default() };
        let title = p.layout_job(title);
        let (last, elided) = (title.rows.last().map_or(Rect::ZERO, |r| r.rect()), title.elided);
        let more = last.top();
        let (head, _) = ui.allocate_exact_size(vec2(ui.available_width(), 88.0 + more), Sense::hover());
        let title = s::galley(&p, pos2(head.left(), head.top() + 17.5), Align::Min, title, TEXT);
        if elided {
            ui.interact(title, ui.scope_id().with("points-name"), Sense::hover()).on_hover_text(&name);
        }
        if item.defid != 0 {
            let sign = Rect::from_center_size(pos2(title.left() + last.right() + 14.0, head.top() + more + 18.5), Vec2::splat(16.0));
            let resp = web::spot(ui, "points-link", sign.expand(4.0), t!("Copy link to clipboard"));
            glyphs::paint(ui, sign, glyphs::CHAIN, w::mix(TEXT, Color32::WHITE, web::over(ui, &resp)));
            if resp.clicked() {
                ui.ctx().copy_text(format!("https://store.steampowered.com/points/shop/reward/{}", item.defid));
                ctx.toast(t!("Copied!"));
            }
            resp.on_hover_text(t!("Copy link to clipboard"));
        }
        s::line(&p, pos2(head.left(), head.top() + more + 46.5), Align::Min, kind_word(item), s::font_light(16.0), TEXT);
        if let Some(game) = &game {
            let icon = Rect::from_min_size(head.min + vec2(0.0, more + 64.0), Vec2::splat(24.0));
            w::paint_cover(ui, icon, game_icon.as_deref().unwrap_or(&model::art::header(item.app_id)), CornerRadius::same(3));
            let words = p.layout_no_wrap(game.clone(), s::font_light(12.8), Color32::PLACEHOLDER);
            let link = web::spot(ui, "points-game", icon.with_max_x(icon.right() + 6.0 + words.size().x), game);
            s::galley(&p, pos2(icon.right() + 6.0, icon.center().y), Align::Min, words, TEXT.gamma_multiply(0.6 + 0.4 * web::over(ui, &link)));
            to_game = link.clicked();
        }
        if let Some(points) = points {
            let label = p.layout_no_wrap(t!("Your Balance|points").to_owned(), w::font(12.0), hex(0x4a9ce7));
            let y = head.top() + 44.0;
            let left = head.right() - label.size().x.max(p.layout_no_wrap(web::count(points), w::font(18.0), TEXT).size().x + 8.0);
            coin(&p, pos2(left - 24.0, y), 15.0);
            s::galley(&p, pos2(left, y - 12.0), Align::Min, label, hex(0x4a9ce7));
            s::galley(&p, pos2(left, y + 8.0), Align::Min, s::capitals(&p, &web::count(points), w::font(18.0), 1.3, hex(0xe6f1f7)), hex(0xe6f1f7));
        }
        if let Some(error) = &asked.error {
            ui.add_space(10.0);
            let words = s::lines(ui, error, 14.0, 20.0, BODY);
            let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), words.size().y + 12.0), Sense::hover());
            ui.painter().rect_stroke(rect, CornerRadius::ZERO, Stroke::new(1.0, hex(0xc44848)), egui::StrokeKind::Inside);
            ui.painter().galley(rect.min + vec2(6.0, 6.0), words, BODY);
        }
        ui.add_space(30.0);
        let high = size_of(item).1;
        if high > 0.0 {
            let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), high), Sense::hover());
            preview(ui, t, ctx, rect, item);
            if matches!(step, Step::Own | Step::Equipped) {
                owned_sign(ui.painter(), Rect::from_min_size(rect.min, Vec2::splat(32.0)), Color32::WHITE);
            }
        }
        if item.class == class::PROFILE && !item.items.is_empty() {
            let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 32.0), Sense::hover());
            let (label, font) = (t!("Open Preview in a New Tab"), w::font(14.0));
            let x = row.center().x - p.layout_no_wrap(label.to_owned(), font.clone(), TEXT).size().x / 2.0;
            let link = web::link_at(ui, "points-preview", pos2(x, row.center().y), label, font, TEXT);
            p.hline(link.rect.x_range(), row.center().y + 8.0, Stroke::new(1.0, TEXT));
            if link.clicked() {
                crate::links::open_http(&format!("https://steamcommunity.com/profiles/{}?previewprofile=1&appid={}&itemtype={}", ctx.state.steam_id, item.app_id, item.item_type));
            }
        }
        if asked.parts.is_some() {
            contents(ui, t, ctx, asked, step);
        }
        ui.add_space(30.0);
        if matches!(step, Step::Own | Step::Equipped) && item.bundle.is_none() {
            s::text(ui, &t!("You own {name}.", name = item.name), 16.0, 23.0, Color32::WHITE);
            ui.add_space(10.0);
        }
        let words = match step {
            Step::Take => t!("There is a new sticker on each day of the sale. Use it in the chat, or show it on your profile.").to_owned(),
            Step::Own => how_to_use(item).to_owned(),
            Step::Equipped => now_used(item),
            Step::Unsure if asked.error.is_none() => t!("Steam hasn't said which items you own. It has to before anything is bought.").to_owned(),
            _ => about(item).to_owned(),
        };
        light(ui, &words, 16.0, 23.0, BODY);
        to_game
    }

    /// The buttons at the end, from right to left. True: the box closes.
    fn points_box_buttons(&self, ui: &mut Ui, ctx: &mut Ctx, asked: &mut Asked, step: Step, time: f64) -> bool {
        let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 46.0), Sense::hover());
        if asked.sent.is_some() || asked.reload.is_some() || step == Step::Loading {
            s::busy_ring(ui, row.right_center() - vec2(20.0, 0.0), 18.0, 4.0);
            // Without an answer the box can still be left: nothing was bought.
            if step == Step::Loading && asked.sent.is_none() {
                return act(ui, &mut (row.right() - 60.0), row.top(), t!("Cancel"), Look::Grey, false).clicked();
            }
            return false;
        }
        let online = ctx.state.link == client::Link::Online;
        let (mut x, y) = (row.right(), row.top());
        let item = asked.item.clone();
        let web_page = |ui: &Ui, x: &mut f32, label: &str| {
            if act(ui, x, y, label, Look::Blue, false).clicked() {
                crate::links::open_http("https://store.steampowered.com/points/howitworks");
                return true;
            }
            false
        };
        let mut ui = ui.new_child(UiBuilder::new().max_rect(row));
        let ui = &mut ui;
        let last = |ui: &Ui, x: &mut f32, label: &str| {
            let button = act(ui, x, y, label, Look::Grey, false);
            // Nothing that costs points is under the key that opened the box.
            w::autofocus(&button, true);
            button.clicked()
        };
        match step {
            Step::Loading => false,
            Step::Buy | Step::Take => {
                let closed = last(ui, &mut x, t!("Cancel"));
                // The second click on the card that opened the box falls on the price.
                let ready = s::settled(ui, ("points", item.defid)) && online;
                let label = if step == Step::Take { t!("Get My Sticker!").to_owned() } else { t!("{n} Points", n = web::count(asked.cost(ctx.state))) };
                if ui.add_enabled_ui(ready, |ui| act(ui, &mut x, y, &label, Look::Blue, step == Step::Buy)).inner.clicked() {
                    ctx.send(if step == Step::Take { Command::TakeGift { language: i18n::language().steam_name().into() } } else { Command::BuyReward(asked.order(ctx.state)) });
                    (asked.sent, asked.error) = (Some((Sent::Buy, time)), None);
                }
                closed
            }
            Step::Unsure => {
                let closed = last(ui, &mut x, t!("Close"));
                if act(ui, &mut x, y, t!("Ask Steam what I own"), Look::Blue, false).clicked() {
                    if asked.free {
                        ctx.send(Command::LoadGift { language: i18n::language().steam_name().into() });
                    } else {
                        asked.look(ctx);
                    }
                    asked.sent = Some((Sent::Look, time));
                }
                closed
            }
            Step::NeedGame => last(ui, &mut x, t!("Cancel")) || web_page(ui, &mut x, t!("Game Ownership Required")),
            Step::TooFew(_) => last(ui, &mut x, t!("Cancel")) || web_page(ui, &mut x, t!("How To Get Points")),
            Step::NewPrice => {
                let closed = last(ui, &mut x, t!("Cancel"));
                if act(ui, &mut x, y, t!("Reload Price"), Look::Blue, false).clicked() {
                    let (api, id) = (self.api.clone(), item.defid);
                    asked.reload = Some(self.fetch(async move { api.rewards_by_id(&[id]).await }));
                }
                closed
            }
            Step::Own if matches!(item.class, class::STICKER | class::EMOTICON | class::CHAT_EFFECT) => {
                let closed = last(ui, &mut x, t!("Later"));
                if act(ui, &mut x, y, t!("Open Chat"), Look::Green, false).clicked() {
                    crate::steam::friends::open_later(ui.ctx());
                    return true;
                }
                closed
            }
            // Aurora has no choice of a startup movie, so there is nothing to press for one.
            Step::Own if item.bundle.is_none() && item.class != class::STARTUP_MOVIE => {
                let closed = last(ui, &mut x, t!("Later"));
                let id = ctx.state.owned_items.get(&item.app_id).and_then(|m| m.get(&item.item_type)).copied();
                if let Some(id) = id
                    && ui.add_enabled_ui(online, |ui| act(ui, &mut x, y, t!("Equip Now"), Look::Green, false)).inner.clicked()
                {
                    ctx.send(Command::EquipReward { class: item.class, app_id: item.app_id, id });
                    (asked.sent, asked.error) = (Some((Sent::Equip, time)), None);
                }
                closed
            }
            Step::Own | Step::Equipped => {
                let closed = last(ui, &mut x, t!("Close"));
                if item.class != class::STARTUP_MOVIE && item.class != class::KEYBOARD && act(ui, &mut x, y, t!("View My Profile"), Look::Blue, false).clicked() {
                    ctx.navigate("profile", None);
                    return true;
                }
                closed
            }
        }
    }
}

/// What the item costs, each line with the space over it.
fn points_box_cost(ui: &Ui, state: &client::State, asked: &Asked, step: Step) -> Vec<(f32, Arc<egui::Galley>)> {
    let faint = |text: &str| thin(ui, text, 16.0, 23.0, BODY.gamma_multiply(0.5));
    let mut lines = Vec::new();
    match step {
        Step::NeedGame => lines.push((15.0, faint(&t!("This item is for people who own {game}.", game = asked.game(state).0.as_deref().unwrap_or(t!("its game")))))),
        Step::TooFew(short) => lines.push((15.0, faint(&t!("This item costs {n} points. You are {short} points short of it.", n = web::count(asked.cost(state)), short = web::count(short))))),
        _ => {}
    }
    if step != Step::Take {
        lines.push((15.0, thin(ui, t!("Points spent on this item don't come back."), 14.4, 20.0, SMALL)));
    }
    // Steam leaves the sum to the reader.
    if let (Step::Buy, Some(points)) = (step, state.points_balance) {
        lines.push((4.0, thin(ui, &t!("Points left after this: {n}", n = web::count(points.saturating_sub(asked.cost(state)))), 14.4, 20.0, BODY)));
    }
    lines
}

/// Thin text that wraps.
fn thin(ui: &Ui, text: &str, size: f32, height: f32, color: Color32) -> Arc<egui::Galley> {
    let format = egui::TextFormat { line_height: Some(height), ..egui::TextFormat::simple(s::font_light(size), color) };
    let mut job = egui::text::LayoutJob::single_section(text.to_owned(), format);
    job.wrap.max_width = ui.available_width();
    ui.painter().layout_job(job)
}

/// [`thin`] text in its place. Returns where it is.
fn light(ui: &mut Ui, text: &str, size: f32, height: f32, color: Color32) -> Rect {
    let galley = thin(ui, text, size, height, color);
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), galley.size().y), Sense::hover());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, text));
    ui.painter().galley(rect.min, galley, color);
    rect
}

/// The items of a bundle or of a game profile, and which of them the account has.
fn contents(ui: &mut Ui, t: &Theme, ctx: &Ctx, asked: &Asked, step: Step) {
    let Some(mut parts) = asked.contents() else {
        if !asked.lost_contents() {
            w::loading(ui, t, t!("Loading…"));
        }
        return;
    };
    let profile = asked.item.bundle.is_none();
    parts.sort_by_key(|p| p.in_bundle());
    if profile {
        parts.insert(0, asked.item.clone());
    }
    for (i, part) in parts.iter().enumerate() {
        let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 61.0), Sense::hover());
        let row = Rect::from_min_max(row.min + vec2(if profile && i == 0 { 0.0 } else { 20.0 }, 0.0), row.max - vec2(0.0, 2.0));
        let p = ui.painter().clone();
        p.rect_filled(row, CornerRadius::ZERO, Color32::from_black_alpha(0x40));
        let picture = Rect::from_min_size(row.min + vec2(4.0, 4.0), Vec2::splat(50.0));
        p.rect_filled(picture, CornerRadius::ZERO, Color32::from_black_alpha(0x80));
        if !part.image.is_empty() && !w::paint_contain(ui, picture, part.in_use(), egui::Align2::CENTER_CENTER) && part.image.ends_with(".avif") {
            s::play_glyph(&p, picture.shrink(16.0), hex(0x5f87b0));
        }
        let x = picture.right() + 10.0;
        s::line(&p, pos2(x, row.top() + 14.0), Align::Min, &part.name, w::font_bold(14.0), hex(0x969696));
        // Steam calls the profile itself so in this list.
        let kind = if profile && i == 0 { t!("Special Profile|steam") } else { kind_word(part) };
        s::line(&p, pos2(x, row.top() + 33.0), Align::Min, kind, s::font_light(12.0), hex(0x969696));
        if owned(ctx.state, part.app_id, part.item_type) == Some(true) && step == Step::Buy {
            let green = hex(0xa4d007).gamma_multiply(0.7);
            let words = s::line(&p, pos2(row.right() - 10.0, row.center().y), Align::Max, &t!("Already Owned").to_uppercase(), w::font_bold(12.0), green);
            s::tick(&p, Rect::from_center_size(pos2(words.left() - 15.0, row.center().y), Vec2::splat(12.0)), 2.0, green, 1.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use client::Event;

    fn sticker() -> RewardItem {
        RewardItem { defid: 5, app_id: 440, class: class::STICKER, item_type: 9, name: "Owl".into(), cost: 1000, ..Default::default() }
    }

    /// An account with so many points and, of game 440, the items with these numbers.
    fn state(points: u64, items: &[u32]) -> client::State {
        let mut state = client::State { steam_id: 7, points_balance: Some(points), reward_apps: Some([440].into()), ..Default::default() };
        state.owned_items.insert(440, items.iter().map(|i| (*i, 900 + u64::from(*i))).collect());
        state
    }

    #[test]
    fn the_box_follows_what_steam_has_said() {
        let of = |item: RewardItem, state: &client::State| Asked::new(item, false).step(state);
        assert_eq!(of(sticker(), &state(4000, &[])), Step::Buy);
        assert_eq!(of(sticker(), &state(300, &[])), Step::TooFew(700));
        assert_eq!(of(sticker(), &state(0, &[9])), Step::Own, "nothing to pay for");
        assert_eq!(of(sticker(), &client::State::default()), Step::Loading, "no price can be pressed before Steam has said what is owned");
        let emoticon = |app_id| RewardItem { class: class::EMOTICON, app_id, ..sticker() };
        let mut mine = state(4000, &[]);
        mine.owned_items.insert(620, Default::default());
        assert_eq!([of(emoticon(440), &mine), of(emoticon(620), &mine)], [Step::Buy, Step::NeedGame]);
        assert_eq!(of(RewardItem { app_id: 620, ..sticker() }, &mine), Step::Buy, "stickers are for everybody");
    }

    #[test]
    fn a_lost_answer_sells_nothing_until_steam_has_told_what_is_there() {
        let mut asked = Asked::new(sticker(), false);
        let mut now = state(4000, &[]);
        let hear = |asked: &mut Asked, state: &mut client::State, event: Event| {
            state.apply(&event);
            asked.event(&event);
            asked.step(state)
        };
        let has = |items: &[u32]| Event::OwnedItems { apps: vec![440], result: Ok(items.iter().map(|i| (440, *i, 1)).collect()) };
        let no_answer = || Event::OwnedItems { apps: vec![440], result: Err("timeout".into()) };
        let bought = |result| Event::RewardBought { defid: 5, result };

        asked.sent = Some((Sent::Buy, 0.0));
        // The list is asked for with the purchase, and comes before its end.
        assert_eq!(hear(&mut asked, &mut now, no_answer()), Step::Buy);
        assert!(asked.sent.is_some());
        assert_eq!(hear(&mut asked, &mut now, bought(Err(Miss::Unknown))), Step::Unsure);
        let look = |asked: &mut Asked| (asked.sent, asked.waits) = (Some((Sent::Look, 0.0)), vec![Wait::Items(440)]);
        look(&mut asked);
        assert_eq!(hear(&mut asked, &mut now, no_answer()), Step::Unsure);
        look(&mut asked);
        assert_eq!(hear(&mut asked, &mut now, has(&[1])), Step::Buy, "it isn't there: the price can be pressed again");
        assert_eq!(asked.error, Some(words_for(Miss::Nothing)));
        (asked.unsure, asked.error) = (true, None);
        look(&mut asked);
        assert_eq!(hear(&mut asked, &mut now, has(&[9])), Step::Own);

        let mut asked = Asked::new(sticker(), false);
        asked.sent = Some((Sent::Buy, 0.0));
        let mut now = state(4000, &[]);
        assert_eq!(hear(&mut asked, &mut now, Event::RewardBought { defid: 6, result: Ok(()) }), Step::Buy, "another item");
        assert_eq!(hear(&mut asked, &mut now, bought(Err(Miss::Refused(PRICE_CHANGED)))), Step::NewPrice);
    }

    #[test]
    fn what_the_profile_shows_is_in_use() {
        let frame = RewardItem { class: class::AVATAR_FRAME, small: "https://x/items/440/ab.png".into(), image: "https://x/items/440/cd.png".into(), ..sticker() };
        let mut now = state(0, &[9]);
        assert_eq!(Asked::new(frame.clone(), false).step(&now), Step::Own);
        now.profiles.insert(7, model::ProfileInfo { avatar_frame: Some("https://y/items/440/ab.png".into()), ..Default::default() });
        assert_eq!(Asked::new(frame, false).step(&now), Step::Equipped);
        assert_eq!(Asked::new(sticker(), false).step(&now), Step::Own);
    }

    #[test]
    fn a_bundle_costs_what_is_missing() {
        let part = |defid, item_type, cost| RewardItem { defid, item_type, cost, ..sticker() };
        let bundle = RewardItem { defid: 8, class: 0, item_type: 0, items: vec![1, 2, 3], bundle: Some(10), ..sticker() };
        let mut asked = Asked::new(bundle, false);
        assert_eq!(asked.step(&state(9000, &[])), Step::Loading);
        let parts = Some(Arc::new(std::sync::Mutex::new(Load::Ready(vec![part(1, 1, 500), part(2, 2, 1000), part(3, 3, 101)]))));
        asked.parts = Some(Arc::new(std::sync::Mutex::new(Load::Ready(vec![]))));
        assert_eq!((asked.step(&state(9000, &[])), asked.lost_contents()), (Step::Loading, true), "not owned because nothing is known of it");
        asked.parts = parts;
        let some = state(9000, &[2]);
        assert_eq!((asked.step(&some), asked.cost(&some)), (Step::Buy, 541));
        assert_eq!(asked.order(&some), Order { defid: 8, cost: 541, gives: vec![(440, 1), (440, 3)] });
        assert_eq!(asked.step(&state(0, &[1, 2, 3])), Step::Own);
    }

    #[test]
    fn the_free_item_is_named_once_it_is_taken() {
        let mut asked = Asked::new(RewardItem { name: "Free".into(), app_id: 0, item_type: 0, ..sticker() }, true);
        let now = state(0, &[]);
        assert_eq!(asked.step(&now), Step::Take);
        asked.sent = Some((Sent::Buy, 0.0));
        asked.event(&Event::Gift { taken: true, result: Ok(client::once::Gift { ready: false, next: 9, item: Some(sticker()) }) });
        assert_eq!((asked.step(&now), asked.item.name.as_str()), (Step::Own, "Owl"));
    }

    /// The shop with what was sent to Steam. Nothing goes over the network.
    struct Shop {
        store: Store,
        state: client::State,
        egui: egui::Context,
        time: f64,
        sent: Vec<Command>,
        _rt: tokio::runtime::Runtime,
    }

    impl Shop {
        fn new(state: client::State) -> Self {
            let egui = egui::Context::default();
            ::ui::install_fonts(&egui);
            let rt = tokio::runtime::Builder::new_current_thread().build().unwrap();
            let mut store = Store::new(rt.handle().clone(), egui.clone());
            store.points.front.me = state.steam_id;
            Self { store, state: client::State { link: client::Link::Online, ..state }, egui, time: 0.0, sent: Vec::new(), _rt: rt }
        }

        fn with(&mut self, f: impl FnOnce(&mut Store, &Theme, &mut Ctx)) {
            let t = Theme { widget_style: ::ui::WidgetStyle::Steam, ..Theme::nevko() };
            let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
            let client = client::Client::from_sender(tx);
            let (local, mut registry, mut actions) = (local::LocalState::default(), extensions::Registry::default(), Vec::new());
            f(&mut self.store, &t, &mut Ctx::new(&self.state, &local, &t, 1.0, &client, &mut registry, &mut actions));
            self.sent.extend(std::iter::from_fn(|| rx.try_recv().ok()));
        }

        fn hear(&mut self, event: Event) {
            self.state.apply(&event);
            self.with(|store, _, ctx| store.steam_points_event(&event, ctx));
        }

        /// Everything that an open box asks about the account, which has the items with these numbers.
        fn answer(&mut self, points: u64, items: &[u32]) {
            self.hear(Event::PointsBalance(Ok(points)));
            self.hear(Event::RewardApps(Ok(vec![440])));
            self.hear(Event::OwnedItems { apps: vec![440], result: Ok(items.iter().map(|i| (440, *i, 1)).collect()) });
        }

        /// A frame of the box so much later: its texts and where they are.
        fn frame(&mut self, after: f64, size: Vec2, events: Vec<egui::Event>) -> Vec<(Rect, String)> {
            self.time += after;
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, size)), time: Some(self.time), events, ..Default::default() };
            let egui = self.egui.clone();
            let mut out = egui::FullOutput::default();
            self.with(|store, t, ctx| out = egui.run_ui(input, |ui| store.points_box(ui, t, ctx)));
            out.textures_delta.clear();
            fn walk(shape: &Shape, clip: Rect, texts: &mut Vec<(Rect, String)>) {
                match shape {
                    Shape::Text(t) if clip.contains_rect(t.visual_bounding_rect()) => texts.push((t.visual_bounding_rect(), t.galley.job.text.clone())),
                    Shape::Vec(all) => all.iter().for_each(|s| walk(s, clip, texts)),
                    _ => {}
                }
            }
            let mut texts = Vec::new();
            out.shapes.iter().for_each(|s| walk(&s.shape, s.clip_rect, &mut texts));
            texts
        }

        fn click(&mut self, at: egui::Pos2, held: f64) {
            for (after, pressed) in [(0.06, true), (held, false)] {
                self.frame(after, SCREEN, vec![egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() }]);
            }
        }

        fn bought(&self) -> usize {
            self.sent.iter().filter(|c| matches!(c, Command::BuyReward(_) | Command::TakeGift { .. })).count()
        }

        fn step(&self) -> Step {
            self.store.points.front.asked.as_ref().unwrap().step(&self.state)
        }
    }

    const SCREEN: Vec2 = Vec2::new(1268.0, 1384.0);

    fn at(texts: &[(Rect, String)], text: &str) -> Rect {
        texts.iter().find(|t| t.1 == text).unwrap_or_else(|| panic!("no {text:?} in {texts:?}")).0
    }

    #[test]
    fn the_second_click_of_a_double_click_buys_nothing() {
        for (item, free, label) in [(sticker(), false, "1,000 Points"), (RewardItem { app_id: 0, defid: 0, ..sticker() }, true, "Get My Sticker!")] {
            let mut shop = Shop::new(state(4000, &[]));
            let open = |shop: &mut Shop| {
                shop.with(|store, _, ctx| store.ask_points(ctx, &item, free));
                if !free {
                    shop.answer(4000, &[]);
                }
            };
            open(&mut shop);
            // It takes some frames to find its height.
            (0..3).for_each(|_| _ = shop.frame(0.1, SCREEN, vec![]));
            let price = at(&shop.frame(1.0, SCREEN, vec![]), label).center();
            // The last click begins too early and ends late.
            for held in [0.03, 0.5] {
                shop.store.points.front.asked = None;
                shop.frame(0.1, SCREEN, vec![egui::Event::PointerMoved(price)]);
                open(&mut shop);
                (0..3).for_each(|_| _ = shop.frame(0.01, SCREEN, vec![]));
                shop.click(price, held);
                assert_eq!(shop.bought(), 0, "{:?}", shop.sent);
                assert!(shop.store.points.front.asked.is_some());
            }
            shop.frame(0.6, SCREEN, vec![]);
            shop.click(price, 0.1);
            shop.click(price, 0.1);
            assert_eq!(shop.bought(), 1);
        }
    }

    #[test]
    fn the_price_waits_for_what_the_account_has_now() {
        let mut shop = Shop::new(state(300, &[]));
        shop.with(|store, _, ctx| store.ask_points(ctx, &sticker(), false));
        assert!(matches!(shop.sent[..], [Command::LoadPointsBalance, Command::LoadRewardApps, Command::LoadOwnedItems { .. }]), "{:?}", shop.sent);
        assert_eq!(shop.step(), Step::Loading, "the numbers from before are there, and may be old");
        shop.answer(4000, &[]);
        assert_eq!(shop.step(), Step::Buy);
        // One answer is lost: the box says so and asks again when the user wants it.
        shop.with(|store, _, ctx| store.ask_points(ctx, &sticker(), false));
        shop.hear(Event::PointsBalance(Err("closed".into())));
        shop.hear(Event::RewardApps(Ok(vec![440])));
        assert_eq!(shop.step(), Step::Loading);
        shop.hear(Event::OwnedItems { apps: vec![440], result: Ok(vec![]) });
        assert_eq!(shop.step(), Step::Unsure);
    }

    #[test]
    fn a_new_connection_leaves_the_warning_of_a_lost_purchase() {
        let mut shop = Shop::new(state(4000, &[]));
        let login = |steam_id| Event::LoggedIn { steam_id, account: "me".into() };
        shop.with(|store, _, ctx| store.ask_points(ctx, &sticker(), false));
        shop.answer(4000, &[]);
        shop.store.points.front.asked.as_mut().unwrap().sent = Some((Sent::Buy, 0.0));
        for event in [Event::PointsBalance(Err("closed".into())), Event::OwnedItems { apps: vec![440], result: Err("closed".into()) }, Event::RewardBought { defid: 5, result: Err(Miss::Unknown) }, login(7)] {
            shop.hear(event);
        }
        assert_eq!(shop.step(), Step::Unsure);
        assert_eq!(shop.store.points.front.asked.as_ref().unwrap().error, Some(words_for(Miss::Unknown)));
        shop.hear(login(8));
        assert!(shop.store.points.front.asked.is_none(), "another account");
    }

    #[test]
    fn a_clock_that_is_ahead_asks_for_the_free_item_every_five_minutes() {
        let mut shop = Shop::new(state(300, &[]));
        // Taken. The next one comes at 1000 by Steam's clock, and this one says 1300.
        for now in 1300..1900 {
            shop.with(|store, _, ctx| store.ask_gift(ctx, now));
            shop.hear(Event::Gift { taken: false, result: Ok(client::once::Gift { ready: false, next: 1000, item: None }) });
        }
        assert_eq!(shop.sent.len(), 2);
    }

    #[test]
    fn the_cost_and_a_long_name_are_seen_in_a_low_window() {
        let long = RewardItem { name: "Le domaine la nuit".into(), class: class::MINI_BACKGROUND, cost: 1000, ..sticker() };
        for (points, line) in [(4000, "Points left after this: 3,000"), (300, "This item costs 1,000 points. You are 700 points short of it.")] {
            let mut shop = Shop::new(state(points, &[]));
            shop.with(|store, _, ctx| store.ask_points(ctx, &long, false));
            shop.answer(points, &[]);
            shop.frame(0.0, vec2(1010.0, 600.0), vec![]);
            let texts = shop.frame(1.0, vec2(1010.0, 600.0), vec![]);
            assert!(at(&texts, line).bottom() < at(&texts, "Cancel").top());
            at(&texts, "Points spent on this item don't come back.");
            let name = at(&texts, "LE DOMAINE LA NUIT");
            assert!(name.height() > 40.0 && name.bottom() < at(&texts, kind_word(&long)).top() + 4.0, "{texts:?}");
        }
    }
}
