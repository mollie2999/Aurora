//! The picker for emoticons, stickers and room effects, what the field of a
//! chat offers while ":name" is typed, and the reactions under a message. The
//! chats of every theme use them. Sizes, order and texts come from the files of
//! the Steam client; there is no picture of these.

use super::friends::{hand, over};
use super::{effects, glyphs};
use crate::builtin::chat_cards;
use crate::builtin::community::Sender;
use crate::builtin::emoticons::{self, Kind};
use client::{Command, GroupReaction, State as Client};
use egui::{Align2, Color32, Context, CornerRadius, Id, Key, Popup, Rect, Response, Role, ScrollArea, Sense, TextEdit, Ui, UiBuilder, Vec2, WidgetInfo, pos2, vec2};
use i18n::t;
use model::MessageReaction;
use model::chat::{Owned, recent};
use ui::Theme;
use ui::steam_style::{self as s, hex};
use ui::widgets as w;

/// Width and height of the picker.
pub const SIZE: f32 = 364.0;
/// Height of the row with the tabs and the line under it, and of the row with
/// the field at the foot.
const TABS: f32 = 42.0;
const FOOT: f32 = 40.0;

/// What was chosen in the picker.
#[derive(Clone, Debug, PartialEq)]
pub enum Picked {
    Emoticon(String),
    Sticker(String),
    Effect(String),
}

impl Picked {
    /// The reaction, with its type, as Steam's client sends it.
    pub fn reaction(&self) -> Option<(i32, String)> {
        match self {
            Self::Emoticon(name) => Some((1, format!(":{name}:"))),
            Self::Sticker(name) => Some((2, name.clone())),
            Self::Effect(_) => None,
        }
    }

    /// What is sent at once. An emoticon goes into the field, see [`insert`].
    pub fn message(&self) -> Option<String> {
        match self {
            Self::Emoticon(_) => None,
            Self::Sticker(name) => Some(format!("/sticker {name}")),
            Self::Effect(name) => Some(format!("/roomeffect {name}")),
        }
    }
}

/// The colors of the picker, Steam's or those of the theme.
struct Colors {
    /// The line under the tabs and the field.
    field: Color32,
    /// The tab in front.
    front: Color32,
    glyph: Color32,
    title: Color32,
    words: Color32,
    lit: Color32,
}

fn colors(t: &Theme) -> Colors {
    if ui::steam(t) {
        Colors { field: hex(0x2b2c2f), front: hex(0x4297f8), glyph: Color32::WHITE, title: hex(0x808080), words: hex(0xaaaaaa), lit: Color32::from_black_alpha(51) }
    } else {
        Colors { field: t.border, front: t.accent, glyph: t.text, title: t.text_faint, words: t.text_dim, lit: t.surface_hover }
    }
}

fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// What the account owns. Asks Steam for it when that is not known yet, and
/// again after 15 seconds without an answer.
fn owned<'a>(ctx: &Context, state: &'a Client, client: &impl Sender) -> Option<&'a model::chat::Emoticons> {
    if state.emoticons.is_none() && state.online() {
        let (key, time) = (Id::unique("asked-emoticons"), ctx.input(|i| i.time));
        if ctx.data(|d| d.get_temp::<f64>(key)).is_none_or(|asked| time - asked > 15.0) {
            ctx.data_mut(|d| d.insert_temp(key, time));
            client.send(Command::LoadEmoticons);
        }
    }
    state.emoticons.as_ref()
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Tab {
    Recent,
    Emoticons,
    Stickers,
    Effects,
}

impl Tab {
    fn look(self) -> (glyphs::Glyph, &'static str) {
        match self {
            Tab::Recent => (glyphs::RECENT, t!("Recently Used|chat")),
            Tab::Emoticons => (glyphs::FACE, t!("Emoticons")),
            Tab::Stickers => (glyphs::STICKER, t!("Stickers")),
            Tab::Effects => (glyphs::SPARKLES, t!("Room Effects")),
        }
    }
}

/// What the picker remembers while it is open.
#[derive(Clone, Default)]
struct Memory {
    /// The pass in which it was drawn last. It begins anew when it opens.
    pass: u64,
    tab: Option<Tab>,
    filter: String,
}

/// The picker under or over `button`. `effects`: with the room effects, which
/// are no reactions.
pub fn popup(button: &Response, t: &Theme, state: &Client, client: &impl Sender, effects: bool) -> Option<Picked> {
    let show = |ui: &mut Ui| {
        let picked = contents(ui, t, state, client, effects);
        if picked.is_some() {
            ui.close();
        }
        picked
    };
    if ui::steam(t) {
        return super::friends_menu::board(button, egui::RectAlign::TOP_END, show)?;
    }
    Popup::menu(button).align(egui::RectAlign::TOP_END).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show(show)?.inner
}

/// The picker itself.
pub fn contents(ui: &mut Ui, t: &Theme, state: &Client, client: &impl Sender, effects: bool) -> Option<Picked> {
    let c = colors(t);
    let list = owned(ui.ctx(), state, client);
    let (all, _) = ui.allocate_exact_size(Vec2::splat(SIZE), Sense::hover());
    let id = ui.scope_id().with("emoticon-picker");
    let pass = ui.ctx().cumulative_pass_nr();
    let before = ui.data(|d| d.get_temp::<Memory>(id)).filter(|m| m.pass + 1 >= pass);
    // The keyboard goes to the search, and not to the field under the picker.
    // Steam's client gives it to the first picture, which Enter chooses here too.
    let mut to_search = before.is_none();
    let mut memory = before.unwrap_or_default();
    memory.pass = pass;

    let recently = |list: &[Owned]| recent(list, now()).into_iter().cloned().collect::<Vec<_>>();
    let (faces, stickers) = list.map_or((Vec::new(), Vec::new()), |e| (recently(&e.emoticons), recently(&e.stickers)));
    let mut tabs = vec![Tab::Emoticons, Tab::Stickers];
    if !faces.is_empty() || !stickers.is_empty() {
        tabs.insert(0, Tab::Recent);
    }
    if effects {
        tabs.push(Tab::Effects);
    }
    let front = memory.tab.filter(|tab| tabs.contains(tab)).unwrap_or(tabs[0]);
    let gap = (SIZE - 36.0 * tabs.len() as f32) / (tabs.len() + 1) as f32;
    for (n, &tab) in tabs.iter().enumerate() {
        let place = Rect::from_min_size(all.min + vec2(gap + n as f32 * (36.0 + gap), 0.0), vec2(36.0, 40.0));
        let resp = ui.interact(place, id.with(("tab", n)), Sense::click());
        let (glyph, name) = tab.look();
        let is_front = tab == front;
        resp.widget_info(|| WidgetInfo::selected(Role::Tab, true, is_front, name));
        let inner = Rect::from_center_size(place.center_top() + vec2(0.0, 18.0), Vec2::splat(32.0));
        if is_front {
            ui.painter().rect_filled(place.with_min_y(place.bottom() - 4.0), CornerRadius::ZERO, c.front);
        } else if resp.hovered() {
            ui.painter().rect_filled(inner, 4, c.lit);
        }
        // The one in front is a little larger, and all are 80 % bright at rest.
        let size = if is_front { 28.0 } else { 24.0 } - if tab == Tab::Recent { 4.0 } else { 0.0 };
        glyphs::paint(ui, Rect::from_center_size(inner.center(), Vec2::splat(size)), glyph, c.glyph.gamma_multiply(if is_front { 1.0 } else { 0.8 }));
        s::focus(ui, &resp, inner, 4);
        if hand(resp).on_hover_text(name).clicked() {
            memory.tab = Some(tab);
            memory.filter.clear();
            to_search = true;
        }
    }
    ui.painter().rect_filled(Rect::from_min_size(all.min + vec2(0.0, TABS - 2.0), vec2(SIZE, 2.0)), CornerRadius::ZERO, c.field);

    // The field comes first, since Enter in it takes the first one that fits.
    let field = Rect::from_min_max(all.left_bottom() + vec2(6.0, 6.0 - FOOT), all.max - Vec2::splat(6.0));
    ui.painter().rect_filled(field, 2, c.field);
    let edit = TextEdit::singleline(&mut memory.filter)
        .id(id.with("filter"))
        .hint_text(w::text(t!("Search...|chat"), 13.0, c.title))
        .font(w::font(13.0))
        .text_color(if ui::steam(t) { s::TEXT } else { t.text })
        .frame(egui::Frame::NONE)
        .margin(0)
        .align(Align2::LEFT_CENTER);
    let edit = ui.put(field.shrink2(vec2(8.0, 0.0)), edit);
    if to_search {
        edit.request_focus();
    }
    let enter = edit.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));

    let filter = memory.filter.trim().to_lowercase();
    // An emoticon is found by ":name:" too, and by ":na" if it begins with that.
    let fits = |list: &[Owned], kind: Tab| {
        let name = |e: &Owned| if kind == Tab::Emoticons { Kind::Emoticon.label(&e.name) } else { e.name.clone() };
        list.iter().filter(|e| name(e).to_lowercase().contains(&filter)).cloned().collect::<Vec<_>>()
    };
    let empty = model::chat::Emoticons::default();
    let whole = list.unwrap_or(&empty);
    let none = |of: &str| if filter.is_empty() { t!("You have no {things} yet", things = of) } else { t!("No Results|chat").to_string() };
    let sections: Vec<(&str, Vec<Owned>, Tab, String)> = match front {
        Tab::Recent => [(t!("Recent Emoticons"), &faces, Tab::Emoticons), (t!("Recent Stickers"), &stickers, Tab::Stickers)]
            .into_iter()
            .filter(|(_, list, _)| !list.is_empty())
            .map(|(title, list, kind)| (title, fits(list, kind), kind, t!("No Results|chat").to_string()))
            .collect(),
        // Steam stops at a thousand emoticons.
        Tab::Emoticons => vec![(t!("Emoticons"), fits(&whole.emoticons, front).into_iter().take(1000).collect(), front, none(t!("Emoticons")))],
        Tab::Stickers => vec![(t!("Animated stickers"), fits(&whole.stickers, front), front, none(t!("Stickers")))],
        Tab::Effects => vec![(t!("Room effects"), fits(&whole.effects, front), front, none(t!("Room Effects")))],
    };
    let mut picked = None;
    let body = Rect::from_min_max(all.min + vec2(0.0, TABS), pos2(all.right(), all.bottom() - FOOT));
    let mut inner = ui.new_child(UiBuilder::new().id_salt(("picker", front as u8)).max_rect(body.with_min_x(body.left() + 12.0)));
    inner.set_clip_rect(body.intersect(ui.clip_rect()));
    ScrollArea::vertical().id_salt("picker").auto_shrink(false).show(&mut inner, |ui| {
        ui.spacing_mut().item_spacing = Vec2::ZERO;
        for (title, found, kind, none) in &sections {
            let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 35.0), Sense::hover());
            let words = s::capitals(ui.painter(), title, w::font(14.0), 1.5, c.title);
            s::galley(ui.painter(), row.left_center(), egui::Align::Min, words, c.title);
            if list.is_none() {
                ui.label(w::text(t!("Loading..."), 13.0, c.words).italics());
            } else if found.is_empty() {
                ui.label(w::text(none.as_str(), 13.0, c.words).italics());
                if filter.is_empty() {
                    ui.add_space(4.0);
                    shops(ui, *kind, &c);
                }
            } else {
                picked = picked.take().or(grid(ui, state, found, *kind, &c));
            }
        }
    });
    if enter && let Some((found, kind)) = sections.iter().find_map(|(_, found, kind, _)| found.first().map(|e| (e, *kind))) {
        picked = Some(choice(kind, &found.name));
    }
    ui.data_mut(|d| d.insert_temp(id, memory));
    picked
}

fn choice(kind: Tab, name: &str) -> Picked {
    match kind {
        Tab::Stickers => Picked::Sticker(name.to_owned()),
        Tab::Effects => Picked::Effect(name.to_owned()),
        _ => Picked::Emoticon(name.to_owned()),
    }
}

/// Where one can get what one does not have.
fn shops(ui: &mut Ui, kind: Tab, c: &Colors) {
    let page = match kind {
        Tab::Stickers => "stickers",
        Tab::Effects => "chateffects",
        _ => "emoticons",
    };
    // The links stand where the language of the sentence has them.
    let (shop, market) = ('\u{1}', '\u{2}');
    let sentence = if kind == Tab::Emoticons { t!("You will find some in the {shop} or on the {market}", shop = shop, market = market) } else { t!("You will find some in the {shop}", shop = shop) };
    ui.horizontal_wrapped(|ui| {
        for piece in sentence.split_inclusive([shop, market]) {
            for word in piece.trim_end_matches([shop, market]).split_inclusive(' ') {
                ui.label(w::text(word, 13.0, c.words).italics());
            }
            let (label, url) = match piece.chars().last() {
                Some(last) if last == shop => (t!("Points Shop|chat"), format!("https://store.steampowered.com/points/shop/c/{page}")),
                Some(last) if last == market => (t!("Community Market|chat"), "https://steamcommunity.com/market".to_owned()),
                _ => continue,
            };
            if hand(ui.add(egui::Label::new(w::text(label, 13.0, c.front).italics()).sense(Sense::click()))).clicked() {
                crate::links::open_link(&url);
            }
        }
    });
}

/// The pictures side by side. Returns the one that was clicked.
fn grid(ui: &mut Ui, state: &Client, found: &[Owned], kind: Tab, c: &Colors) -> Option<Picked> {
    // The picture, and the room of each with 3 points around it and 1 to the next.
    let (size, step) = match kind {
        Tab::Stickers => (40.0, 48.0),
        Tab::Effects => (64.0, 72.0),
        _ => (28.0, 36.0),
    };
    let columns = ((ui.available_width() / step) as usize).max(1);
    let (all, _) = ui.allocate_exact_size(vec2(ui.available_width(), found.len().div_ceil(columns) as f32 * step), Sense::hover());
    let mut picked = None;
    for (n, e) in found.iter().enumerate() {
        let place = Rect::from_min_size(all.min + vec2((n % columns) as f32, (n / columns) as f32) * step, Vec2::splat(step)).shrink(1.0);
        if !ui.is_rect_visible(place) {
            continue;
        }
        let resp = ui.interact(place, ui.scope_id().with((kind as u8, &e.name)), Sense::click());
        let label = if kind == Tab::Emoticons { Kind::Emoticon.label(&e.name) } else { e.name.clone() };
        resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, &label));
        if resp.hovered() || resp.has_focus() {
            ui.painter().rect_filled(place, 4, c.lit);
        }
        let inside = Rect::from_center_size(place.center(), Vec2::splat(size));
        let resp = match kind {
            Tab::Stickers => {
                emoticons::cell(ui, inside, Kind::Sticker, &e.name, false, c.words);
                emoticons::card(resp, state, Kind::Sticker, &e.name)
            }
            Tab::Effects => {
                effects::icon(ui, inside, &e.name);
                let game = state.app_name(e.app_id).unwrap_or_default().to_owned();
                emoticons::hint(resp, Vec2::splat(80.0), &e.name, &game, |ui, rect| effects::icon(ui, rect, &e.name))
            }
            _ => {
                emoticons::cell(ui, inside.shrink(4.0), Kind::Emoticon, &e.name, false, c.words);
                if e.is_new(now()) {
                    let dot = inside.min + inside.size() * vec2(0.75, 0.2);
                    ui.painter().circle_filled(dot, 6.0, hex(0xff9900).gamma_multiply(0.35));
                    ui.painter().circle_filled(dot, 2.5, hex(0xffff00));
                }
                emoticons::card(resp, state, Kind::Emoticon, &e.name)
            }
        };
        s::focus(ui, &resp, place, 4);
        if hand(resp).clicked() {
            picked = Some(choice(kind, &e.name));
        }
    }
    picked
}

// ---------- in the field ----------

/// Puts `text` in the place of the characters `range` of a field, or at its
/// cursor, and the cursor after it. The field gets the keyboard.
pub fn insert(ctx: &Context, field: Id, input: &mut String, text: &str, range: Option<std::ops::Range<usize>>) {
    let mut edit = TextEdit::load_state(ctx, field).unwrap_or_default();
    let end = input.chars().count();
    let range = range.or_else(|| edit.cursor.char_range().map(|r| r.as_sorted_char_range()).map(|r| r.start.0..r.end.0)).unwrap_or(end..end);
    let byte = |n: usize| input.char_indices().nth(n).map_or(input.len(), |(byte, _)| byte);
    input.replace_range(byte(range.start)..byte(range.end.max(range.start)), text);
    let cursor = egui::text::CCursor::new(range.start.min(end) + text.chars().count());
    edit.cursor.set_char_range(Some(egui::text::CCursorRange::one(cursor)));
    TextEdit::store_state(ctx, field, edit);
    ctx.memory_mut(|m| m.request_focus(field));
}

/// The ":name" before the cursor, by its characters, from two letters on: where
/// it begins, and what was typed of the name.
fn begun(input: &str, cursor: usize) -> Option<(usize, String)> {
    let before: Vec<char> = input.chars().take(cursor).collect();
    let at = before.iter().rposition(|c| matches!(c, ':' | ' ' | '\n'))?;
    let free = at == 0 || matches!(before[at - 1], ' ' | '\n' | ':');
    (before[at] == ':' && free && before.len() - at > 2).then(|| (at, before[at + 1..].iter().collect()))
}

/// Steam's commands in the order of its list, and what each one does. Steam's
/// servers carry them out: a message that begins with one is sent as it is.
fn commands() -> [(&'static str, &'static str); 9] {
    [
        ("/me", t!("Displays text as an action")),
        ("/code", t!("Puts the text in a code block")),
        ("/pre", t!("Shows the text in a fixed-width font and keeps every space")),
        ("/giphy", t!("Posts a random animated GIF that Giphy finds for your text")),
        ("/spoiler", t!("Covers the message until someone points at it")),
        ("/quote", t!("Shows the text as a quotation")),
        ("/random", t!("Draws a random number (/random 1000 or /random 500-1000)")),
        ("/flip", t!("Flip a coin")),
        ("/store", t!("Sends the store page of a Steam game")),
    ]
}

/// One line of the list over a field.
#[derive(Clone, PartialEq, Debug)]
enum Offer {
    Emoticon(String),
    Command(&'static str, &'static str),
    /// A game of the store, whose address is sent.
    Game(u32, String),
}

/// What is typed before the cursor and has a list: where it begins, and the word
/// to look for.
#[derive(PartialEq, Debug)]
enum Typed {
    Name(usize, String),
    Command(String),
    Game(String),
}

fn typed(input: &str, cursor: usize) -> Option<Typed> {
    if let Some((at, name)) = begun(input, cursor) {
        return Some(Typed::Name(at, name));
    }
    let before: String = input.chars().take(cursor).collect();
    if let Some(game) = before.strip_prefix("/store ") {
        return Some(Typed::Game(game.to_owned()));
    }
    before.strip_prefix('/').filter(|word| !word.contains([' ', '\n'])).map(|word| Typed::Command(word.to_lowercase()))
}

/// What a field offers for what is typed in it.
#[derive(Clone, Default)]
pub struct Completion {
    /// Where the ":" or "/" stands.
    at: usize,
    offers: Vec<Offer>,
    lit: usize,
    /// The store is still asked. The games of the word before stay meanwhile.
    waits: bool,
    /// What was chosen and goes out at once.
    send: Option<String>,
}

impl Completion {
    fn key(field: Id) -> Id {
        field.with("completion")
    }

    /// Looks at what is typed and takes the keys that move through the list.
    /// Call it before the field is drawn, which would take them otherwise.
    pub fn keys(ui: &Ui, state: &Client, client: &impl Sender, field: Id, input: &mut String) -> Self {
        let key = Self::key(field);
        let cursor = TextEdit::load_state(ui.ctx(), field).and_then(|e| e.cursor.char_range()).filter(|r| r.is_empty()).map(|r| r.primary.index.0);
        let typed = cursor.filter(|_| ui.memory(|m| m.has_focus(field))).and_then(|cursor| typed(input, cursor).map(|t| (cursor, t)));
        let put_off = key.with("escaped");
        // With Shift or Ctrl a key is for the field: a new line, or a selection.
        let pressed = |key: Key| {
            ui.input_mut(|i| {
                let before = i.events.len();
                i.events.retain(|e| !matches!(e, egui::Event::Key { key: k, pressed: true, modifiers, .. } if *k == key && modifiers.is_none()));
                i.events.len() < before
            })
        };
        // Escape has taken the keyboard from the field before this looks at it.
        if let Some(list) = ui.data(|d| d.get_temp::<Self>(key)).filter(|l| l.waits || !l.offers.is_empty())
            && pressed(Key::Escape)
        {
            ui.data_mut(|d| d.insert_temp(put_off, list.at));
            ui.data_mut(|d| d.remove::<Self>(key));
            ui.memory_mut(|m| m.request_focus(field));
            return Self::default();
        }
        let Some((cursor, typed)) = typed else {
            ui.data_mut(|d| d.remove::<Self>(key));
            ui.data_mut(|d| d.remove::<usize>(put_off));
            return Self::default();
        };
        let at = if let Typed::Name(at, _) = typed { at } else { 0 };
        if ui.data(|d| d.get_temp::<usize>(put_off)) == Some(at) {
            return Self::default();
        }
        let mut list = ui.data(|d| d.get_temp::<Self>(key)).filter(|l| l.at == at).unwrap_or_default();
        list.waits = false;
        let offers: Vec<Offer> = match &typed {
            Typed::Name(_, name) => owned(ui.ctx(), state, client).map_or(Vec::new(), |e| e.complete(name, now()).into_iter().map(|e| Offer::Emoticon(e.name.clone())).collect()),
            Typed::Command(word) => commands().into_iter().filter(|(command, _)| command[1..].starts_with(word.as_str())).map(|(command, help)| Offer::Command(command, help)).collect(),
            Typed::Game(name) => match chat_cards::games(ui.ctx(), state, name) {
                Some(games) => games.into_iter().map(|(app, name)| Offer::Game(app, name)).collect(),
                None => {
                    list.waits = true;
                    list.offers.iter().filter(|offer| matches!(offer, Offer::Game(..))).cloned().collect()
                }
            },
        };
        list.lit = if list.offers == offers { list.lit } else { 0 };
        (list.at, list.offers) = (at, offers);
        if !list.offers.is_empty() {
            let last = list.offers.len() - 1;
            if pressed(Key::ArrowDown) {
                list.lit = if list.lit == last { 0 } else { list.lit + 1 };
            } else if pressed(Key::ArrowUp) {
                list.lit = if list.lit == 0 { last } else { list.lit - 1 };
            } else if pressed(Key::Home) || pressed(Key::PageUp) {
                list.lit = 0;
            } else if pressed(Key::End) || pressed(Key::PageDown) {
                list.lit = last;
            } else if pressed(Key::Enter) || pressed(Key::Tab) {
                list.take(ui.ctx(), field, input, cursor);
            }
        } else if list.waits {
            // The friend would get the command as text.
            pressed(Key::Enter);
        }
        ui.data_mut(|d| d.insert_temp(key, Self { send: None, ..list.clone() }));
        list
    }

    /// Writes what was chosen into the field. A coin is tossed at once and the
    /// address of a game sent at once, as in Steam.
    fn take(&mut self, ctx: &Context, field: Id, input: &mut String, cursor: usize) {
        let Some(chosen) = self.offers.get(self.lit) else { return };
        let word = match chosen {
            Offer::Emoticon(name) => Kind::Emoticon.label(name),
            Offer::Command(command, _) => (*command).to_owned(),
            Offer::Game(app, _) => {
                self.send = Some(store::store_url(*app));
                input.clear();
                self.offers.clear();
                return;
            }
        };
        let tossed = word == "/flip";
        let space = if input.chars().nth(cursor) == Some(' ') { "" } else { " " };
        insert(ctx, field, input, &format!("{word}{space}"), Some(self.at..cursor));
        if tossed {
            self.send = Some(std::mem::take(input).trim().to_owned());
        }
        self.offers.clear();
    }

    /// Draws the list over `place`, the field with its frame. Returns what was
    /// chosen, with a key or here, and goes out at once.
    pub fn show(mut self, ui: &Ui, t: &Theme, field: Id, input: &mut String, place: Rect) -> Option<String> {
        if self.offers.is_empty() {
            return self.send;
        }
        let steam = ui::steam(t);
        let (ground, words, lit, lit_words) = if steam { (hex(0x2c3036), hex(0xadaeaf), hex(0x434953), hex(0xdfe3e6)) } else { (t.raised, t.text_dim, t.surface_hover, t.text) };
        let mut clicked = false;
        egui::Area::new(Self::key(field).with("list")).order(egui::Order::Foreground).pivot(Align2::LEFT_BOTTOM).fixed_pos(place.left_top() - vec2(0.0, 6.0)).show(ui.ctx(), |ui| {
            let shadow = egui::Shadow { offset: [0, 0], blur: 32, spread: 0, color: Color32::from_black_alpha(0xab) };
            egui::Frame::new().fill(ground).shadow(shadow).inner_margin(egui::Margin { left: 12, right: 12, top: 12, bottom: 12 }).show(ui, |ui| {
                ui.set_width((place.width() - 24.0).max(60.0));
                ui.spacing_mut().item_spacing = Vec2::ZERO;
                for (n, offer) in self.offers.iter().enumerate() {
                    let (row, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::click());
                    let label = match offer {
                        Offer::Emoticon(name) => Kind::Emoticon.label(name),
                        Offer::Command(command, _) => (*command).to_owned(),
                        Offer::Game(_, name) => name.clone(),
                    };
                    let on = n == self.lit;
                    resp.widget_info(|| WidgetInfo::selected(Role::Button, true, on, &label));
                    let k = ui.ctx().animate_bool_with_time(resp.id.with("lit"), on, 0.15);
                    if on {
                        ui.painter().rect_filled(row, CornerRadius::ZERO, lit);
                    }
                    let left = row.left() + 22.0 + 8.0 * k;
                    let color = w::mix(words, lit_words, k);
                    if let Offer::Emoticon(name) = offer {
                        emoticons::cell(ui, Rect::from_center_size(pos2(left + 14.0, row.center().y), Vec2::splat(20.0)), Kind::Emoticon, name, false, words);
                        s::line(ui.painter(), pos2(left + 36.0, row.center().y), egui::Align::Min, &label, w::font(14.0), color);
                    } else {
                        let mut job = egui::text::LayoutJob::default();
                        job.append(&label, 0.0, egui::TextFormat::simple(w::font_bold(14.0), color));
                        if let Offer::Command(_, help) = offer {
                            job.append(": ", 0.0, egui::TextFormat::simple(w::font(14.0), color));
                            job.append(help, 0.0, egui::TextFormat::simple(w::font(14.0), if steam { hex(0x9ca4a7) } else { t.text_dim }));
                        }
                        let line = s::cut_job(ui.painter(), job, row.right() - left + 14.0);
                        s::galley(ui.painter(), pos2(left - 14.0, row.center().y), egui::Align::Min, line, color);
                    }
                    if resp.hovered() && ui.input(|i| i.pointer.is_moving()) {
                        self.lit = n;
                    }
                    if hand(resp).clicked() {
                        self.lit = n;
                        clicked = true;
                    }
                }
            });
        });
        if clicked {
            let cursor = begun_end(input, self.at);
            self.take(ui.ctx(), field, input, cursor);
        }
        let send = self.send.take();
        ui.data_mut(|d| d.insert_temp(Self::key(field), self));
        send
    }
}

/// Where the name that begins at `at` ends.
fn begun_end(input: &str, at: usize) -> usize {
    at + 1 + input.chars().skip(at + 1).take_while(|c| !matches!(c, ' ' | '\n' | ':')).count()
}

// ---------- under a message ----------

/// The reactions under a message, and the button to add one. Returns the
/// reaction to add or take back.
pub fn reactions(ui: &mut Ui, t: &Theme, state: &Client, client: &impl Sender, list: &[MessageReaction], whose: &Whose) -> Option<(i32, String, bool)> {
    if list.is_empty() {
        return None;
    }
    let steam = ui::steam(t);
    let mut out = None;
    ui.add_space(4.0);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(5.0, 4.0);
        for r in list {
            let kind = if r.reaction_type == 2 { Kind::Sticker } else { Kind::Emoticon };
            let name = r.reaction.trim_matches(':');
            let words = ui.painter().layout_no_wrap(r.count.to_string(), s::font_light(10.0), Color32::PLACEHOLDER);
            let (rect, resp) = ui.allocate_exact_size(vec2(30.0 + words.size().x, 24.0), Sense::click());
            let label = kind.label(name);
            resp.widget_info(|| WidgetInfo::selected(Role::Button, true, r.reacted, format!("{label} {}", r.count)));
            let k = over(ui, &resp);
            let (rest, lit) = if steam { (hex(0x33363d), hex(0x40434a)) } else { (t.surface, t.surface_hover) };
            ui.painter().rect_filled(rect, 4, w::mix(rest, lit, k));
            if r.reacted {
                // Steam's file has the color of this line, but no width for it.
                let color = if steam { hex(0x8d8e94) } else { t.accent };
                ui.painter().rect_stroke(rect, 4, egui::Stroke::new(1.0, color), egui::StrokeKind::Inside);
            }
            emoticons::cell(ui, Rect::from_center_size(pos2(rect.left() + 13.0, rect.center().y), Vec2::splat(if kind == Kind::Sticker { 20.0 } else { 18.0 })), kind, name, false, s::TEXT_DIM);
            s::galley(ui.painter(), pos2(rect.left() + 27.0, rect.center().y + 1.0), egui::Align::Min, words, if steam { hex(0xdddddd) } else { t.text_dim });
            s::focus(ui, &resp, rect, 4);
            let people = if resp.contains_pointer() { others(ui.ctx(), state, client, r, whose) } else { Vec::new() };
            let resp = emoticons::hint(hand(resp), Vec2::splat(44.0), &who(r, &label, &people), "", |ui, rect| emoticons::cell(ui, rect, kind, name, true, s::TEXT_DIM));
            if resp.clicked() {
                out = Some((r.reaction_type, r.reaction.clone(), !r.reacted));
            }
        }
        let (rect, resp) = ui.allocate_exact_size(Vec2::splat(23.0), Sense::click());
        if let Some(picked) = add_button(ui, t, state, client, rect, resp) {
            out = toggled(list, &picked);
        }
    });
    out
}

/// The button with a face that opens the picker for a reaction.
pub fn add_button(ui: &Ui, t: &Theme, state: &Client, client: &impl Sender, rect: Rect, resp: Response) -> Option<Picked> {
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, t!("React")));
    let color = if ui::steam(t) { hex(0x8492a4) } else { t.text_dim };
    glyphs::paint(ui, rect.shrink(2.0), glyphs::FACE, w::mix(color.gamma_multiply(0.6), color, over(ui, &resp)));
    s::focus(ui, &resp, rect, 4);
    popup(&hand(resp), t, state, client, false)
}

/// The entries for reactions in the menu of a message, for the themes other than
/// Steam's: the emoticons used last, and the picker.
pub fn reaction_entries(ui: &mut Ui, t: &Theme, state: &Client, client: &impl Sender, list: &[MessageReaction]) -> Option<(i32, String, bool)> {
    let mut picked = None;
    let used = owned(ui.ctx(), state, client).map_or(Vec::new(), |e| recent(&e.emoticons, now()));
    ui.horizontal(|ui| {
        for e in used.into_iter().take(6) {
            let (rect, resp) = ui.allocate_exact_size(Vec2::splat(28.0), Sense::click());
            resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, Kind::Emoticon.label(&e.name)));
            if resp.hovered() || resp.has_focus() {
                ui.painter().rect_filled(rect, 4, t.surface_hover);
            }
            emoticons::cell(ui, rect.shrink(4.0), Kind::Emoticon, &e.name, false, t.text_dim);
            if hand(emoticons::card(resp, state, Kind::Emoticon, &e.name)).clicked() {
                picked = Some(Picked::Emoticon(e.name.clone()));
            }
        }
    });
    ui.menu_button(t!("React"), |ui| picked = picked.take().or(contents(ui, t, state, client, false)));
    if picked.is_some() {
        ui.close();
    }
    toggled(list, &picked?)
}

/// Choosing a reaction that one has given takes it back.
pub fn toggled(list: &[MessageReaction], picked: &Picked) -> Option<(i32, String, bool)> {
    let (kind, reaction) = picked.reaction()?;
    let given = list.iter().any(|r| r.reaction_type == kind && r.reaction == reaction && r.reacted);
    Some((kind, reaction, !given))
}

/// Where a message is, for the names of those who reacted to it.
pub enum Whose {
    /// In the chat with this friend.
    Friend(model::SteamId),
    Group { group_id: model::GroupChatId, chat_id: model::ChatRoomId, message: (u32, u32) },
}

/// The first people who gave a reaction, without oneself. A group tells only how
/// many there are, so the names are asked for while the pointer is on it, and
/// again after 15 seconds without an answer.
fn others(ctx: &Context, state: &Client, client: &impl Sender, r: &MessageReaction, whose: &Whose) -> Vec<String> {
    let name = |id: &model::SteamId| state.persona(*id).display_name();
    let count = r.count.saturating_sub(u32::from(r.reacted));
    match whose {
        _ if count == 0 => Vec::new(),
        Whose::Friend(friend) => vec![name(friend)],
        Whose::Group { group_id, chat_id, message } => {
            let reaction = GroupReaction { chat_id: *chat_id, message: *message, reaction: r.reaction.clone() };
            if let Some(people) = state.reactors.get(&reaction) {
                return people.iter().filter(|id| **id != state.steam_id).map(name).collect();
            }
            let (key, time) = (Id::unique(("asked-reactors", &reaction)), ctx.input(|i| i.time));
            if ctx.data(|d| d.get_temp::<f64>(key)).is_none_or(|asked| time - asked > 15.0) {
                ctx.data_mut(|d| d.insert_temp(key, time));
                client.send(Command::LoadReactors { group_id: *group_id, reaction, reaction_type: r.reaction_type });
            }
            Vec::new()
        }
    }
}

/// Who reacted, in Steam's words: up to three names, or two and how many more.
fn who(r: &MessageReaction, label: &str, others: &[String]) -> String {
    let all = r.count.max(1);
    // Steam names three at most, oneself first.
    let others = &others[..others.len().min(if r.reacted { 2 } else { 3 })];
    let named = others.len() as u32 + u32::from(r.reacted);
    match (r.reacted, others, all.saturating_sub(named)) {
        (true, [], 0) => t!("{reaction} from you", reaction = label),
        (true, [a], 0) => t!("{reaction} from you and {name}", name = a, reaction = label),
        (true, [a, b, ..], 0) => t!("{reaction} from you, {a} and {b}", a = a, b = b, reaction = label),
        (false, [a], 0) => t!("{reaction} from {name}", name = a, reaction = label),
        (false, [a, b], 0) => t!("{reaction} from {a} and {b}", a = a, b = b, reaction = label),
        (false, [a, b, c, ..], 0) => t!("{reaction} from {a}, {b} and {c}", a = a, b = b, c = c, reaction = label),
        (true, [a, ..], _) => t!("{reaction} from you, {a} and {n} others", a = a, n = all - 2, reaction = label),
        (false, [a, b, ..], _) => t!("{reaction} from {a}, {b} and {n} others", a = a, b = b, n = all - 2, reaction = label),
        (true, [], 1) => t!("{reaction} from you and {n} other", n = 1, reaction = label),
        (true, [], n) => t!("{reaction} from you and {n} others", n = n, reaction = label),
        (false, _, _) if all == 1 => t!("{reaction} from one person", reaction = label),
        (false, _, _) => t!("{reaction} from {n} people", n = all, reaction = label),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Event, Modifiers, PointerButton, RawInput, Shape};
    use model::chat::Emoticons;
    use std::cell::RefCell;

    struct Sent(RefCell<Vec<Command>>);

    impl Sender for Sent {
        fn send(&self, cmd: Command) {
            self.0.borrow_mut().push(cmd);
        }
    }

    struct Bench {
        egui: Context,
        theme: Theme,
        state: Client,
        sent: Sent,
        time: f64,
    }

    impl Bench {
        fn new() -> Self {
            let egui = Context::default();
            egui_extras::install_image_loaders(&egui);
            // What is drawn can be drawn once a frame.
            egui.options_mut(|o| o.max_passes = std::num::NonZeroUsize::MIN);
            ui::install_fonts(&egui);
            let theme = Theme { widget_style: ui::WidgetStyle::Steam, ..Theme::nevko() };
            theme.apply(&egui);
            let owned = |name: &str, last_used| Owned { name: name.into(), last_used, received: 5, ..Default::default() };
            let emoticons = Emoticons { emoticons: vec![owned("steamhappy", 0), owned("steamsad", 0), owned("luv", now() - 60)], stickers: vec![owned("Dog", 0)], effects: vec![owned("snow", 0)] };
            let state = Client { link: client::Link::Online, emoticons: Some(emoticons), ..Default::default() };
            Self { egui, theme, state, sent: Sent(Default::default()), time: 0.0 }
        }

        fn frame<R>(&mut self, events: Vec<Event>, add: impl FnOnce(&mut Ui, &Theme, &Client, &Sent) -> R) -> (R, Vec<Shape>) {
            self.time += 0.1;
            let input = RawInput { screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(400.0, 500.0))), time: Some(self.time), events, ..Default::default() };
            let (mut add, mut result) = (Some(add), None);
            let mut out = self.egui.clone().run_ui(input, |ui| result = result.take().or_else(|| add.take().map(|add| add(ui, &self.theme, &self.state, &self.sent))));
            out.textures_delta.clear();
            (result.unwrap(), out.shapes.into_iter().map(|s| s.shape).collect())
        }

        fn picker(&mut self, events: Vec<Event>, effects: bool) -> (Option<Picked>, Vec<Shape>) {
            self.frame(events, |ui, t, state, client| contents(ui, t, state, client, effects))
        }

        fn click(&mut self, at: egui::Pos2, effects: bool) -> Option<Picked> {
            let button = |pressed| Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
            [vec![Event::PointerMoved(at)], vec![button(true)], vec![button(false)]].map(|events| self.picker(events, effects).0).into_iter().flatten().next()
        }
    }

    fn texts(shapes: &[Shape]) -> Vec<String> {
        shapes.iter().filter_map(|s| if let Shape::Text(t) = s { Some(t.galley.text().to_owned()) } else { None }).collect()
    }

    #[test]
    fn the_picker_has_steams_sizes_and_tabs() {
        let mut b = Bench::new();
        b.picker(vec![], true);
        let shapes = b.picker(vec![], true).1;
        let rects: Vec<_> = shapes.iter().filter_map(|s| if let Shape::Rect(r) = s { Some((r.rect, r.fill)) } else { None }).collect();
        let line = rects.iter().find(|r| r.1 == hex(0x2b2c2f)).unwrap().0;
        assert_eq!((line.width(), line.height()), (SIZE, 2.0));
        let top = line.bottom() - TABS;
        let field = rects.iter().filter(|r| r.1 == hex(0x2b2c2f)).nth(1).unwrap().0;
        assert_eq!((field.size(), field.bottom() - top), (vec2(352.0, 28.0), SIZE - 6.0));
        let front = |shapes: &[Shape]| shapes.iter().find_map(|s| if let Shape::Rect(r) = s { (r.fill == hex(0x4297f8)).then_some(r.rect) } else { None }).unwrap();
        // The recent ones are in front. Four tabs of 36 leave five gaps of 44.
        assert_eq!((front(&shapes).left() - line.left(), front(&shapes).size()), (44.0, vec2(36.0, 4.0)));
        assert!(texts(&shapes).iter().any(|t| t == "RECENT EMOTICONS"), "{:?}", texts(&shapes));

        // A reaction is no room effect, and without anything used there is nothing recent.
        b.state.emoticons.as_mut().unwrap().emoticons.pop();
        let shapes = b.picker(vec![], false).1;
        assert_eq!(front(&shapes).left() - line.left(), (SIZE - 72.0) / 3.0);
        assert!(texts(&shapes).iter().any(|t| t == "EMOTICONS"));
    }

    #[test]
    fn a_click_chooses_and_enter_takes_the_first_that_fits() {
        let mut b = Bench::new();
        let shapes = b.picker(vec![], true).1;
        let line = shapes.iter().find_map(|s| if let Shape::Rect(r) = s { (r.fill == hex(0x2b2c2f)).then_some(r.rect) } else { None }).unwrap();
        let tab = |n: f32| line.left_bottom() + vec2(44.0 + 18.0 + 80.0 * n, -24.0);
        let first = line.left_bottom() + vec2(12.0 + 18.0, 35.0 + 18.0);
        assert_eq!(b.click(first, true), Some(Picked::Emoticon("luv".into())));
        for (n, picked) in [(1.0, Picked::Emoticon("steamhappy".into())), (2.0, Picked::Sticker("Dog".into())), (3.0, Picked::Effect("snow".into()))] {
            assert_eq!(b.click(tab(n), true), None);
            assert_eq!(b.click(first, true), Some(picked));
        }
        // The search has the keyboard at once, also after another tab.
        b.click(tab(1.0), true);
        b.picker(vec![Event::Text("SAD".into())], true);
        let shapes = b.picker(vec![], true).1;
        assert!(!shapes.iter().any(|s| matches!(s, Shape::Rect(r) if !r.stroke.is_empty())), "no line around the field");
        let enter = Event::Key { key: Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE };
        assert_eq!(b.picker(vec![enter], true).0, Some(Picked::Emoticon("steamsad".into())));
        // It begins anew when it was closed.
        b.frame(vec![], |_, _, _, _| ());
        b.picker(vec![], true);
        assert!(texts(&b.picker(vec![], true).1).iter().any(|t| t == "RECENT EMOTICONS"));
    }

    #[test]
    fn a_search_takes_the_colons_of_a_name() {
        for (typed, found) in [(":steamsad:", vec![":steamsad:"]), (":ste", vec![":steamhappy:", ":steamsad:"]), ("sad", vec![":steamsad:"]), (":sad", vec![]), (":", vec![":steamhappy:", ":steamsad:", ":luv:"])] {
            let mut b = Bench::new();
            let shapes = b.picker(vec![], true).1;
            let line = shapes.iter().find_map(|s| if let Shape::Rect(r) = s { (r.fill == hex(0x2b2c2f)).then_some(r.rect) } else { None }).unwrap();
            b.click(line.left_bottom() + vec2(44.0 + 18.0 + 80.0, -24.0), true);
            b.picker(vec![Event::Text(typed.into())], true);
            // Without a picture the name stands in its place, cut where it is too long.
            let texts = texts(&b.picker(vec![], true).1);
            let seen: Vec<_> = texts.iter().filter(|t| t.starts_with(':') && *t != typed || *t == ":steamsad:" && typed != ":steamsad:").collect();
            assert_eq!(texts.iter().any(|t| t == "No Results"), found.is_empty(), "{typed}: {texts:?}");
            assert!(seen.len() <= found.len(), "{typed}: {texts:?}");
        }
    }

    #[test]
    fn the_card_of_a_reaction_stands_over_it() {
        let mut b = Bench::new();
        let list = [MessageReaction { reaction_type: 1, reaction: ":luv:".into(), count: 1, reacted: true }];
        let mut draw = |events| {
            b.frame(events, |ui, t, state, client| {
                ui.add_space(300.0);
                reactions(ui, t, state, client, &list, &Whose::Friend(2));
            })
            .1
        };
        // At the left edge a card in the middle over it would not fit.
        draw(vec![Event::PointerMoved(egui::pos2(20.0, 320.0))]);
        fn rect(shapes: &[Shape], color: Color32) -> Option<Rect> {
            shapes.iter().find_map(|s| match s {
                Shape::Rect(r) => (r.fill == color).then_some(r.rect),
                // The card with its shadow.
                Shape::Vec(shapes) => rect(shapes, color),
                _ => None,
            })
        }
        let mut shapes = Vec::new();
        for _ in 0..8 {
            shapes = draw(vec![]);
        }
        let (card, reaction) = (rect(&shapes, hex(0x1c1d22)).expect("the card"), rect(&shapes, hex(0x40434a)).expect("the reaction"));
        assert!(card.bottom() <= reaction.top() && card.left() >= 0.0, "{card:?} over {reaction:?}");
    }

    #[test]
    fn the_card_of_a_reaction_names_three_people() {
        let names: Vec<String> = ["Ada", "Bo", "Cy"].map(String::from).into();
        let of = |count, reacted, known: usize| who(&MessageReaction { reaction_type: 1, reaction: ":luv:".into(), count, reacted }, "<3", &names[..known]);
        for (count, reacted, known, said) in [
            (1, true, 0, "<3 from you"),
            (2, true, 1, "<3 from you and Ada"),
            (3, true, 2, "<3 from you, Ada and Bo"),
            (5, true, 2, "<3 from you, Ada and 3 others"),
            (1, false, 1, "<3 from Ada"),
            (2, false, 2, "<3 from Ada and Bo"),
            (3, false, 3, "<3 from Ada, Bo and Cy"),
            (9, false, 3, "<3 from Ada, Bo and 7 others"),
            // Before Steam has told the names.
            (2, true, 0, "<3 from you and 1 other"),
            (4, true, 0, "<3 from you and 3 others"),
            (1, false, 0, "<3 from one person"),
            (4, false, 0, "<3 from 4 people"),
        ] {
            assert_eq!(of(count, reacted, known), said);
        }
    }

    #[test]
    fn the_names_in_a_group_are_asked_for_under_the_pointer() {
        let mut b = Bench::new();
        let r = MessageReaction { reaction_type: 1, reaction: ":luv:".into(), count: 2, reacted: false };
        let whose = Whose::Group { group_id: 7, chat_id: 8, message: (50, 1) };
        let ask = |b: &mut Bench| b.frame(vec![], |ui, _, state, client| others(ui.ctx(), state, client, &r, &whose)).0;
        assert!(ask(&mut b).is_empty() && ask(&mut b).is_empty());
        let sent = b.sent.0.take();
        let [Command::LoadReactors { group_id: 7, reaction, reaction_type: 1 }] = &sent[..] else { panic!("{sent:?}") };
        b.state.reactors.insert(reaction.clone(), vec![2, b.state.steam_id]);
        assert_eq!(ask(&mut b).len(), 1, "oneself is not among the others");
    }

    #[test]
    fn the_list_is_asked_for_once() {
        let mut b = Bench::new();
        b.state.emoticons = None;
        for _ in 0..5 {
            b.picker(vec![], true);
        }
        assert!(matches!(b.sent.0.take()[..], [Command::LoadEmoticons]));
        b.time += 16.0;
        b.picker(vec![], true);
        assert_eq!(b.sent.0.take().len(), 1, "Steam did not answer");
        // Without a connection there is nobody to ask.
        b.state.link = client::Link::Offline;
        b.time += 16.0;
        b.picker(vec![], true);
        assert!(b.sent.0.take().is_empty());
    }

    #[test]
    fn what_is_chosen_is_sent_as_steam_does() {
        let (face, sticker, effect) = (Picked::Emoticon("luv".into()), Picked::Sticker("Dog".into()), Picked::Effect("snow".into()));
        assert_eq!([&face, &sticker, &effect].map(|p| p.message()), [None, Some("/sticker Dog".into()), Some("/roomeffect snow".into())]);
        let given = |reaction_type, reaction: &str, reacted| MessageReaction { reaction_type, reaction: reaction.into(), count: 1, reacted };
        let list = [given(1, ":luv:", true), given(2, "Dog", false)];
        assert_eq!(toggled(&list, &face), Some((1, ":luv:".into(), false)));
        assert_eq!(toggled(&list, &sticker), Some((2, "Dog".into(), true)));
        assert_eq!(toggled(&[], &face), Some((1, ":luv:".into(), true)));
        assert_eq!(toggled(&list, &effect), None);
    }

    #[test]
    fn a_name_begins_at_a_colon_of_its_own() {
        for (input, found) in [(":st", Some((0, "st"))), ("well :st", Some((5, "st"))), ("a\n:st", Some((2, "st"))), (":a::st", Some((3, "st"))), ("é :st", Some((2, "st"))), (":s", None), ("at 12:30", None), (":st ", None), ("st", None), ("", None)] {
            assert_eq!(begun(input, input.chars().count()), found.map(|(at, name)| (at, name.to_owned())), "{input}");
        }
        assert_eq!(begun(":steam rest", 3), Some((0, "st".into())), "only what is before the cursor");
        assert_eq!(begun_end(":steam rest", 0), 6);
    }

    #[test]
    fn a_slash_at_the_beginning_is_a_command() {
        let of = |input: &str| typed(input, input.chars().count());
        assert_eq!(of("/"), Some(Typed::Command("".into())));
        assert_eq!(of("/Sp"), Some(Typed::Command("sp".into())));
        assert_eq!(of("/store portal 2"), Some(Typed::Game("portal 2".into())));
        assert_eq!(of("/me :ste"), Some(Typed::Name(4, "ste".into())));
        for none in ["", "and /", "/me waves", "/random 5", " /me", "//a\n", "/storefront x"] {
            assert_eq!(of(none), None, "{none}");
        }
    }

    /// A field with its list. Returns what it sent.
    fn field(b: &mut Bench, input: &mut String, events: Vec<Event>) -> (Option<String>, Vec<String>) {
        let id = Id::unique("field");
        let (sent, shapes) = b.frame(events, |ui, t, state, client| {
            let list = Completion::keys(ui, state, client, id, input);
            let enter = ui.input(|i| i.key_pressed(Key::Enter));
            let place = Rect::from_min_size(pos2(10.0, 450.0), vec2(300.0, 30.0));
            let edit = ui.put(place, TextEdit::singleline(input).id(id));
            // Asking each time would give the arrows to other widgets.
            if !edit.has_focus() {
                edit.request_focus();
            }
            list.show(ui, t, id, input, place).or_else(|| enter.then(|| format!("sent: {input}")))
        });
        fn of(shape: &Shape, all: &mut Vec<String>) {
            match shape {
                Shape::Text(t) => all.push(t.galley.text().to_owned()),
                Shape::Vec(shapes) => shapes.iter().for_each(|s| of(s, all)),
                _ => {}
            }
        }
        let mut all = Vec::new();
        shapes.iter().for_each(|s| of(s, &mut all));
        (sent, all)
    }

    fn press(key: Key) -> Vec<Event> {
        vec![Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }]
    }

    #[test]
    fn enter_completes_a_command_before_it_sends_it() {
        let mut b = Bench::new();
        let mut input = String::new();
        field(&mut b, &mut input, vec![]);
        field(&mut b, &mut input, vec![Event::Text("/".into())]);
        field(&mut b, &mut input, vec![]);
        let list = field(&mut b, &mut input, vec![]).1;
        for (command, _) in commands() {
            assert!(list.iter().any(|line| line.starts_with(&format!("{command}: "))), "{command}: {list:?}");
        }
        field(&mut b, &mut input, vec![Event::Text("sp".into())]);
        field(&mut b, &mut input, vec![]);
        assert_eq!(field(&mut b, &mut input, press(Key::Enter)).0, None);
        assert_eq!(input, "/spoiler ");
        // The list is gone, so the next one sends.
        field(&mut b, &mut input, vec![Event::Text("he dies".into())]);
        assert_eq!(field(&mut b, &mut input, press(Key::Enter)).0.as_deref(), Some("sent: /spoiler he dies"));

        // The arrows go round, Tab chooses, and a coin is tossed at once.
        input = "/".into();
        insert(&b.egui, Id::unique("field"), &mut input, "", None);
        field(&mut b, &mut input, vec![]);
        for key in [Key::ArrowUp, Key::ArrowUp] {
            field(&mut b, &mut input, press(key));
        }
        assert_eq!(field(&mut b, &mut input, press(Key::Tab)).0.as_deref(), Some("/flip"));
        assert_eq!(input, "");

        // Escape puts the list away; then Enter sends what is written.
        field(&mut b, &mut input, vec![Event::Text("/co".into())]);
        field(&mut b, &mut input, vec![]);
        field(&mut b, &mut input, press(Key::Escape));
        assert_eq!(field(&mut b, &mut input, press(Key::Enter)).0.as_deref(), Some("sent: /co"));
    }

    #[test]
    fn a_game_of_the_store_is_sent_by_its_address() {
        let mut b = Bench::new();
        let mut input = String::new();
        field(&mut b, &mut input, vec![]);
        chat_cards::tests::know_games("zork", &[(570, "Zork II"), (900, "Zork")]);
        field(&mut b, &mut input, vec![Event::Text("/store Zork".into())]);
        field(&mut b, &mut input, vec![]);
        let list = field(&mut b, &mut input, vec![]).1;
        assert!(list.iter().any(|line| line == "Zork II"), "{list:?}");
        field(&mut b, &mut input, press(Key::ArrowDown));
        assert_eq!(field(&mut b, &mut input, press(Key::Enter)).0.as_deref(), Some("https://store.steampowered.com/app/900"));
        assert_eq!(input, "");
    }

    #[test]
    fn a_game_that_is_looked_for_does_not_go_out_as_text() {
        let mut b = Bench::new();
        let mut input = String::new();
        field(&mut b, &mut input, vec![]);
        field(&mut b, &mut input, vec![Event::Text("/store Quu".into())]);
        assert_eq!(field(&mut b, &mut input, press(Key::Enter)).0, None);
        assert_eq!(input, "/store Quu");
        chat_cards::tests::know_games("quu", &[(7, "Quux")]);
        let sees = |b: &mut Bench, input: &mut String| {
            field(b, input, vec![]);
            field(b, input, vec![]).1.iter().any(|line| line == "Quux")
        };
        assert!(sees(&mut b, &mut input));
        // The list stays until the answer for the next letter is there.
        field(&mut b, &mut input, vec![Event::Text("z".into())]);
        assert!(sees(&mut b, &mut input));
        chat_cards::tests::know_games("quuz", &[]);
        assert!(!sees(&mut b, &mut input));
        // The store has nothing by that name.
        assert_eq!(field(&mut b, &mut input, press(Key::Enter)).0.as_deref(), Some("sent: /store Quuz"));

        // Escape stops the wait.
        input.clear();
        field(&mut b, &mut input, vec![Event::Text("/store quuy".into())]);
        field(&mut b, &mut input, vec![]);
        field(&mut b, &mut input, press(Key::Escape));
        assert_eq!(field(&mut b, &mut input, press(Key::Enter)).0.as_deref(), Some("sent: /store quuy"));
    }

    #[test]
    fn a_name_goes_where_the_cursor_is() {
        let ctx = Context::default();
        let field = Id::unique("field");
        let mut input = "é and".to_owned();
        insert(&ctx, field, &mut input, ":luv:", None);
        assert_eq!(input, "é and:luv:", "at the end of a field that was never touched");
        insert(&ctx, field, &mut input, ":a:", Some(0..1));
        assert_eq!(input, ":a: and:luv:");
        insert(&ctx, field, &mut input, "!", None);
        assert_eq!(input, ":a:! and:luv:", "after what was put in last");
        input.clear();
        insert(&ctx, field, &mut input, ":a:", None);
        assert_eq!(input, ":a:", "the text was sent meanwhile");
    }
}
