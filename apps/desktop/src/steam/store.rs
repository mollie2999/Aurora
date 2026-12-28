//! The store in the Steam interface: a child module of `builtin::store`, so
//! that its views reach the state and the requests of the store. The pages of
//! the discovery queue and of the Points Shop keep Aurora's own form.

use super::*;
use crate::steam::glyphs;
use crate::steam::web_style::{self as web, Look, Mark};
use egui::{Id, Pos2, Response, Vec2};
use store::query::{Due, QueryItem};
use ui::steam_style::{self as s, hex};

#[path = "store_bar.rs"]
mod bar;
#[path = "store_cart.rs"]
mod cart;
#[path = "store_charts.rs"]
mod charts;
#[path = "store_game.rs"]
mod game;
#[path = "store_home.rs"]
mod home;
#[path = "store_lists.rs"]
mod lists;
#[path = "store_search.rs"]
mod search;

pub(super) use bar::field;
pub(crate) use bar::{address, arg_of_url};

/// What the views remember between frames. It is the field `steam` of [`Store`].
#[derive(Default)]
pub(super) struct State {
    bar: bar::State,
    search: search::State,
    game: game::State,
    charts: charts::State,
    home: home::State,
    /// The games on the wishlist, read once per frame.
    wished: HashSet<AppId>,
    /// The languages that the account wants, by Steam's names. The first is its main one.
    languages: Vec<String>,
    pub(super) hide: Hide,
}

/// What stays out of the results of a search. It is kept for the next start:
/// Steam keeps it with the account.
#[derive(Clone, Copy, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub(super) struct Hide {
    ignored: bool,
    owned: bool,
    wished: bool,
}

impl State {
    /// Another page of the store opens: the panel of the bar goes, and the films of a game end.
    pub(super) fn close_menu(&mut self) {
        self.bar = Default::default();
        self.quiet();
    }

    /// The country or the language has changed: all that Steam has said is of no
    /// use, while what the user looks for stays.
    pub(super) fn forget_answers(&mut self) {
        let search = std::mem::take(&mut self.search).without_answers();
        *self = Self { search, hide: self.hide, ..Default::default() };
    }

    /// The store is not on screen: nothing plays there.
    pub(super) fn quiet(&mut self) {
        self.game.stop_films();
    }
}

/// The widest a page gets, and the front page, whose arrows stand beside it.
const WIDE: f32 = 1200.0;
const FRONT: f32 = 1152.0;

impl Store {
    /// The whole page inside its scroll area. `false`: another theme.
    pub(super) fn steam_page(&mut self, ui: &mut Ui, t: &Theme, ctx: &mut Ctx) -> bool {
        if !ui::steam(t) {
            return false;
        }
        self.steam.wished = self.wishlist_entries(ctx).unwrap_or_default().into_iter().map(|w| w.0).collect();
        self.steam.languages = ctx.state.store_recs.as_ref().map(|r| r.languages.clone()).filter(|l| !l.is_empty()).unwrap_or_else(|| vec![i18n::language().steam_name().to_owned()]);
        let top = ui.cursor().top();
        let spacing = std::mem::take(&mut ui.spacing_mut().item_spacing);
        if self.view == View::Home {
            self.steam_renew();
        }
        if let Some(art) = self.sale() {
            home::sale_ground(ui, &art);
            if w::image_state(ui, &art.banner) == w::ImageState::Missing {
                self.steam_no_sale();
            }
        }
        self.steam_bar(ui, t, ctx);
        match self.view.clone() {
            View::Home => self.steam_home(ui, ctx.state.steam_id != 0),
            View::App(id) => match if self.allowed.contains(&id) { Some(false) } else { self.gated(id) } {
                Some(false) => self.app_page(ui, t, ctx, id),
                gate => {
                    ui.spacing_mut().item_spacing = spacing;
                    match gate {
                        Some(_) => self.mature_gate(ui, t, id),
                        None => w::loading(ui, t, t!("Loading game…")),
                    }
                }
            },
            View::Discovery(pos) => {
                ui.add_space(8.0);
                ui.spacing_mut().item_spacing = spacing;
                self.discovery_page(ui, t, ctx, pos);
            }
            View::Points => self.steam_points(ui, t, ctx),
            View::Section(id) => self.steam_section(ui, t, &id),
            View::Search(_) | View::Creator(..) | View::Browse => self.steam_results(ui, ctx),
            View::Wishlist | View::WishlistOf(_) => self.steam_wishlist(ui, t, ctx),
            View::Cart => self.steam_cart(ui, t, ctx),
            View::Charts(chart) => self.steam_charts(ui, &chart),
        }
        ui.spacing_mut().item_spacing = Vec2::ZERO;
        // The links stand at the end of the window when the page is short. One point
        // more than it holds: without a scroll bar the middle would lie elsewhere.
        let room = ui.clip_rect().height() - 281.0 - (ui.cursor().top() - top);
        ui.add_space(room.max(60.0));
        web::footer(ui, Some(hex(0x111b25)));
        true
    }

    fn steam_mark(&self, id: AppId) -> Mark {
        if self.owned.contains(&id) {
            Mark::Owned
        } else if self.steam.wished.contains(&id) {
            Mark::Wished
        } else {
            Mark::None
        }
    }

    /// The suggestions under the search field, with the marks of the account.
    pub(super) fn steam_suggestions(&mut self, ctx: &egui::Context, field: Rect, items: &[Item], loading: bool) -> (Option<usize>, bool) {
        let marked: Vec<(Item, Mark)> = items.iter().map(|i| (i.clone(), self.steam_mark(i.app_id))).collect();
        bar::suggestions(ctx, field, &marked, loading, &mut self.suggest.sel)
    }

    /// A card of the front page. A click opens the game.
    fn steam_card(&mut self, ui: &mut Ui, id: impl std::hash::Hash + std::fmt::Debug, rect: Rect, item: &Item) {
        if self.safe(item.app_id).is_none() {
            // Its content is not known yet: no picture before that.
            ui.painter().rect_filled(rect.with_max_y(rect.bottom() - 28.0), web::SQUARE, hex(0x16283a));
            return;
        }
        let pictures = [item.large.as_deref().unwrap_or(&item.header), item.header.as_str()];
        let (resp, picture) = web::card(ui, id, rect, &item.name, &pictures, &item.price, self.steam_mark(item.app_id));
        self.micro(ui, item.app_id, picture, web::SQUARE, resp.hovered());
        if resp.clicked() {
            self.open(View::App(item.app_id));
        }
    }

    /// Rows of `columns` cards, 12 apart.
    fn steam_grid(&mut self, ui: &mut Ui, id: &str, items: &[Item], columns: usize) {
        let size = card_size(ui.available_width(), columns);
        for (r, row) in items.chunks(columns).enumerate() {
            let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), size.y + 12.0), Sense::hover());
            for (i, item) in row.iter().enumerate() {
                let rect = Rect::from_min_size(line.min + vec2(i as f32 * (size.x + 12.0), 0.0), size);
                self.steam_card(ui, (id, r, i), rect, item);
            }
        }
    }
}

/// When a game came out or is due, as closely as Steam tells it. "" if it does not.
fn release_day(item: &QueryItem) -> String {
    if !item.coming_soon {
        return if item.released > 0 { ui::date(item.released) } else { String::new() };
    }
    let (year, month, _) = ui::calendar_date(item.released);
    match item.due {
        Due::Day => ui::date(item.released),
        Due::Month => {
            let months = [
                t!("January"), t!("February"), t!("March"), t!("April"), t!("May|month"), t!("June"),
                t!("July"), t!("August"), t!("September"), t!("October"), t!("November"), t!("December"),
            ];
            let name = months[month as usize - 1];
            match i18n::language() {
                i18n::Lang::Chinese => format!("{year}年{month}月"),
                i18n::Lang::French => format!("{} {year}", name.to_lowercase()),
                i18n::Lang::Spanish => format!("{} de {year}", name.to_lowercase()),
                _ => format!("{name} {year}"),
            }
        }
        Due::Quarter => match month {
            1..=3 => t!("Q1 {year}", year = year),
            4..=6 => t!("Q2 {year}", year = year),
            7..=9 => t!("Q3 {year}", year = year),
            _ => t!("Q4 {year}", year = year),
        },
        Due::Year => year.to_string(),
        Due::Words => i18n::tr_dyn(&item.release_text),
    }
}

/// `columns` cards side by side in `width`, 12 apart.
fn card_size(width: f32, columns: usize) -> Vec2 {
    let wide = ((width - 12.0 * (columns as f32 - 1.0)) / columns as f32).floor();
    vec2(wide, web::card_height(wide))
}

/// Text in the middle of an empty page.
fn note(ui: &mut Ui, title: &str, body: &str) {
    ui.add_space(60.0);
    for (text, font, color) in [(title, w::font(20.0), Color32::WHITE), (body, w::font(14.0), web::GREY)] {
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 32.0), Sense::hover());
        s::galley(ui.painter(), rect.center(), Align::Center, web::cut(ui.painter(), text, font, color, rect.width()), color);
    }
    ui.add_space(40.0);
}

/// A store for tests, on a page of the width of Steam's.
#[cfg(test)]
struct Bench {
    store: Store,
    state: client::State,
    egui: egui::Context,
    theme: Theme,
    time: f64,
    /// What the pointer does in the next frame, and what the store has asked Steam for.
    events: Vec<egui::Event>,
    sent: Vec<client::Command>,
    /// What it told the user.
    toasts: Vec<String>,
    // Nothing drives it: what the store asks for is never sent.
    _rt: tokio::runtime::Runtime,
}

#[cfg(test)]
impl Bench {
    fn new() -> Self {
        let egui = egui::Context::default();
        ui::install_fonts(&egui);
        let theme = Theme { widget_style: ui::WidgetStyle::Steam, ..Theme::nevko() };
        theme.apply(&egui);
        let rt = tokio::runtime::Builder::new_current_thread().build().unwrap();
        let store = Store::new(rt.handle().clone(), egui.clone());
        Self { store, state: client::State { steam_id: 1, ..Default::default() }, egui, theme, time: 0.0, events: Vec::new(), sent: Vec::new(), toasts: Vec::new(), _rt: rt }
    }

    /// One picture of what `add` draws: its rectangles with their colors, and its texts.
    fn frame(&mut self, mut add: impl FnMut(&mut Store, &mut Ui, &Theme, &mut Ctx)) -> (Vec<(Rect, Color32)>, Vec<(Rect, String)>) {
        fn walk(shape: &egui::Shape, rects: &mut Vec<(Rect, Color32)>, texts: &mut Vec<(Rect, String)>) {
            match shape {
                egui::Shape::Rect(r) => rects.push((r.rect, r.fill)),
                egui::Shape::Text(t) => texts.push((t.visual_bounding_rect(), t.galley.text().to_owned())),
                egui::Shape::Vec(parts) => parts.iter().for_each(|s| walk(s, rects, texts)),
                _ => {}
            }
        }
        self.time += 1.0;
        let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1252.0, 1240.0))), time: Some(self.time), events: std::mem::take(&mut self.events), ..Default::default() };
        let (sender, mut sent) = tokio::sync::mpsc::unbounded_channel();
        let client = client::Client::from_sender(sender);
        let (local, mut registry, mut actions) = (local::LocalState::default(), extensions::Registry::default(), Vec::new());
        let mut ctx = Ctx::new(&self.state, &local, &self.theme, 1.0, &client, &mut registry, &mut actions);
        let (store, theme) = (&mut self.store, &self.theme);
        let mut out = self.egui.run_ui(input, |ui| {
            egui::CentralPanel::default().frame(egui::Frame::NONE).show(ui, |ui| add(store, ui, theme, &mut ctx));
        });
        out.textures_delta.clear();
        self.sent.extend(std::iter::from_fn(|| sent.try_recv().ok()));
        self.toasts.extend(actions.into_iter().filter_map(|a| if let extensions::Action::Toast(text) = a { Some(text) } else { None }));
        let (mut rects, mut texts) = (Vec::new(), Vec::new());
        out.shapes.iter().for_each(|s| walk(&s.shape, &mut rects, &mut texts));
        (rects, texts)
    }

    /// The same after a click at `at`.
    fn click(&mut self, at: Pos2, mut add: impl FnMut(&mut Store, &mut Ui, &Theme, &mut Ctx)) -> (Vec<(Rect, Color32)>, Vec<(Rect, String)>) {
        self.events = vec![egui::Event::PointerMoved(at)];
        self.frame(&mut add);
        for pressed in [true, false] {
            self.events = vec![egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() }];
            // Less than a second apart: longer is not a click.
            self.time -= 0.9;
            self.frame(&mut add);
        }
        self.frame(add)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_game_is_due_as_closely_as_steam_tells() {
        // 14 January 2027.
        let item = |due| QueryItem { released: 1_799_949_600, coming_soon: true, release_text: "Coming soon".into(), due, ..Default::default() };
        let days = [Due::Day, Due::Month, Due::Quarter, Due::Year, Due::Words].map(|due| release_day(&item(due)));
        assert_eq!(days, ["14 Jan 2027", "January 2027", "Q1 2027", "2027", "Coming soon"]);
        // One that is out has its day, whatever was told before.
        assert_eq!(release_day(&QueryItem { coming_soon: false, ..item(Due::Year) }), "14 Jan 2027");
        assert_eq!(release_day(&QueryItem { due: Due::Words, ..Default::default() }), "");
    }

    #[test]
    fn cards_have_the_sizes_of_the_front_page() {
        assert_eq!(card_size(FRONT, 4), vec2(279.0, 188.0));
        // In a panel, which takes 16 at each side.
        assert_eq!(card_size(FRONT - 32.0, 3), vec2(365.0, 237.0));
        assert_eq!(card_size(FRONT - 32.0, 5), vec2(214.0, 151.0));
    }

    #[test]
    fn suggestions_begin_27_before_the_field_and_end_with_the_button() {
        let mut bench = Bench::new();
        bench.store.bar_query = "hades".into();
        bench.store.suggest.open = true;
        // egui only measures the panel in its first frame.
        bench.frame(|store, ui, t, ctx| store.steam_bar(ui, t, ctx));
        let (rects, _) = bench.frame(|store, ui, t, ctx| store.steam_bar(ui, t, ctx));
        let button = rects.iter().find(|r| r.1 == s::BLUE && r.0.height() == 34.0).expect("the button of the field").0;
        let field = rects.iter().find(|r| r.0.height() == 34.0 && r.0.right() == button.left()).expect("the field").0;
        // The entry for the whole search has the width of the panel but for 10 at each side.
        let all = rects.iter().find(|r| r.1 == hex(0x414854)).expect("the last entry").0;
        assert_eq!((all.left() - 10.0, all.right() + 10.0), (field.left() - 27.0, button.right()));
    }
}
