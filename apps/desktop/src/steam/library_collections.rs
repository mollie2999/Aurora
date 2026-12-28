//! The collections, and the lists that look like one: hidden games and soundtracks.

use super::filter::{self, ChipLook, Chips, Choice, Rules};
use super::home::{Game, Order, cut, scroll_page, sort_by};
use super::*;
use crate::steam::cover::{self, Size};
use crate::steam::glyphs;
use egui::{Id, Mesh, Pos2, Role, Shape, Vec2, WidgetInfo};
use ui::steam_style::{self as s, hex};

const SQUARE: CornerRadius = CornerRadius::ZERO;

/// What these views remember between frames.
#[derive(Default)]
pub(super) struct State {
    renaming: Option<Renaming>,
    /// The pages of the dynamic collections show their filters to change them,
    /// all of them until one is closed, as in Steam.
    pub(super) editing: bool,
    /// The question before the dynamic collection with this key becomes a simple one.
    freezing: Option<String>,
}

/// The name that is typed for a collection.
struct Renaming {
    /// The [`collection_key`] of the collection.
    key: String,
    text: String,
    /// The last picture with the field.
    drawn: (egui::Context, u64),
}

impl Renaming {
    fn new(ui: &Ui, collection: &Collection) -> Self {
        Self { key: collection_key(collection), text: collection.name.clone(), drawn: (ui.ctx().clone(), ui.ctx().cumulative_pass_nr()) }
    }
}

/// Behind these pages: light from the left, darker towards the corners.
fn backdrop(ui: &Ui, page: Rect) {
    const N: u32 = 24;
    let center = page.lerp_inside(vec2(0.33, 0.45));
    let mut mesh = Mesh::default();
    for j in 0..=N {
        for i in 0..=N {
            let p = page.lerp_inside(vec2(i as f32, j as f32) / N as f32);
            let d = ((p - center) / page.size()).length();
            mesh.colored_vertex(p, w::mix(hex(0x313d53), hex(0x101314), d.min(1.0)));
        }
    }
    for j in 0..N {
        for i in 0..N {
            let a = j * (N + 1) + i;
            mesh.add_triangle(a, a + 1, a + N + 1);
            mesh.add_triangle(a + N + 1, a + 1, a + N + 2);
        }
    }
    ui.painter().add(mesh);
}

/// A line that fades out to the right.
fn rule(ui: &Ui, from: f32, to: f32, y: f32, color: Color32) {
    if to > from {
        w::gradient(ui.painter(), Rect::from_x_y_ranges(from..=to, y - 0.5..=y + 0.5), color, Color32::TRANSPARENT, true);
    }
}

impl Library {
    /// "Your collections".
    pub(crate) fn steam_collections(&mut self, ui: &mut Ui, _t: &Theme, ctx: &mut Ctx) -> bool {
        let page = ui.max_rect();
        let size = Size::of(page.size());
        let stock = self.steam_stock(ctx);
        backdrop(ui, page);
        scroll_page(ui, "steam-collections", 1200.0, |ui| {
            let (head, _) = ui.allocate_exact_size(vec2(ui.available_width(), 48.0), Sense::hover());
            let (left, right, y) = (head.left() + 25.0, head.right() - 25.0, head.top() + 36.0);
            let title = s::capitals(ui.painter(), t!("Your Collections|steam"), s::font_light(16.0), 2.0, Color32::from_white_alpha(204));
            let end = s::galley(ui.painter(), pos2(left, y), Align::Min, title, Color32::from_white_alpha(204)).right();
            let help = Rect::from_center_size(pos2(end + 15.0, y + 1.0), Vec2::splat(16.0));
            let resp = ui.interact(help, ui.scope_id().with("steam-collections-help"), Sense::hover());
            ui.painter().circle_filled(help.center(), 8.0, Color32::from_white_alpha(42));
            s::line(ui.painter(), help.center(), Align::Center, "?", w::font_medium(12.0), hex(0xabaeb3));
            let (simple, dynamic) = (t!("Collections|help"), t!("Dynamic Collections|help"));
            // Steam's text goes on about its favorites, which have no tile here.
            resp.on_hover_text(t!("{collections} hold the games that you put in them yourself. {dynamic} are filled by the filters you set. {favorites}", collections = simple, dynamic = dynamic, favorites = "").trim_end());
            rule(ui, help.right() + 16.0, right, y, Color32::from_white_alpha(51));

            let (side, gap) = match size {
                Size::Small => (130.0, vec2(12.0, 20.0)),
                Size::Medium => (175.0, vec2(18.0, 24.0)),
                Size::Large => (200.0, vec2(24.0, 30.0)),
            };
            ui.add_space(16.0);
            let mut order: Vec<Option<usize>> = (0..self.collections.len()).map(Some).collect();
            order.sort_by(|a, b| {
                let name = |i: &Option<usize>| self.collections[i.expect("a collection")].name.as_str();
                model::cmp_ignore_case(name(a), name(b))
            });
            order.insert(0, None);
            let columns = (((right - left + gap.x) / (side + gap.x)).floor() as usize).max(1);
            for line in order.chunks(columns) {
                let (space, _) = ui.allocate_exact_size(vec2(ui.available_width(), side + gap.y), Sense::hover());
                for (i, tile) in line.iter().enumerate() {
                    let rect = Rect::from_min_size(pos2(left + (side + gap.x) * i as f32, space.top()), Vec2::splat(side));
                    match tile {
                        Some(index) => self.steam_collection_tile(ui, ctx, rect, *index, &stock, size, false),
                        None => self.steam_new_collection_tile(ui, rect, size),
                    }
                }
            }
        });
        true
    }

    /// The tile that makes a new collection.
    fn steam_new_collection_tile(&mut self, ui: &mut Ui, rect: Rect, size: Size) {
        let resp = ui.interact(rect, ui.scope_id().with("steam-new-collection"), Sense::click());
        let dragging = self.dragging_game.is_some();
        let (over, dropped) = self.check_drop_on_rect(ui, rect);
        // The words change as soon as several games are picked, the border once they are dragged.
        let label = if dragging || !self.picked().is_empty() { t!("Drop games here to start a new collection") } else { t!("Create a new collection|steam") };
        resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, label));
        let k = ui.ctx().animate_bool_with_time(resp.id, resp.hovered(), 0.2);
        let radius = CornerRadius::same(5);
        if dragging {
            ui.painter().add(cover::drop_frame(rect, over, 5.0));
        } else {
            // The border is white at 13 %, 53 % under the pointer.
            ui.painter().rect_stroke(rect, radius, Stroke::new(2.0, Color32::from_white_alpha((34.0 + 102.0 * k) as u8)), egui::StrokeKind::Inside);
        }
        let (text, spacing) = if size == Size::Small { (12.0, 1.0) } else { (14.0, 2.0) };
        let foot = rect.bottom() - if size == Size::Small { 14.0 } else { 40.0 };
        let name = tile_name(ui, rect, foot, label, w::font_medium(text), spacing);
        let mut plus = pos2(rect.center().x + 0.5, rect.top() + rect.height() * 0.434 + 0.5);
        // By Steam's stylesheet the plus lies on a text of four lines or more. Here it makes room.
        if name.min < plus.y + 7.0 {
            plus.y = (name.min - 12.0).max(rect.top() + 16.0);
        }
        let arm = 10.5 * (1.0 + 0.2 * k);
        let stroke = Stroke::new(3.0, w::mix(s::TEXT, Color32::WHITE, k));
        ui.painter().line_segment([plus - vec2(arm, 0.0), plus + vec2(arm, 0.0)], stroke);
        ui.painter().line_segment([plus - vec2(0.0, arm), plus + vec2(0.0, arm)], stroke);
        s::focus(ui, &resp, rect, radius);
        if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
            self.naming = Some(Naming::default());
        }
        if let Some(game) = dropped {
            self.naming = Some(Naming { games: self.dropped(game).into_iter().collect(), ..Default::default() });
        }
    }

    /// A collection as a square with its covers in perspective, its name and
    /// the number of its games. On the home page the tiles are as wide as a cover.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn steam_collection_tile(&mut self, ui: &mut Ui, ctx: &mut Ctx, rect: Rect, index: usize, stock: &[Game], size: Size, shelf: bool) {
        if !ui.is_rect_visible(rect) {
            return;
        }
        let Some(collection) = self.collections.get(index) else { return };
        let name = collection.name.clone();
        let games: Vec<&Game> = stock.iter().filter(|g| collection.games.contains(&g.id)).collect();
        let listed = games.iter().filter(|g| g.listed).count();
        let count = if listed == games.len() { format!("( {listed} )") } else { format!("( {listed}/{} )", games.len()) };
        let resp = ui.interact(rect, ui.scope_id().with(("steam-collection", index)), Sense::click());
        resp.widget_info(|| WidgetInfo::labeled(Role::Link, true, &name));
        let held = self.takes_dragged(Some(index));
        let (over, dropped) = if held { self.check_drop_on_rect(ui, rect) } else { (false, None) };

        let k = ui.ctx().animate_bool_with_time(resp.id, resp.hovered() || resp.has_focus(), 0.2);
        let p = ui.painter();
        let radius = CornerRadius::same(5);
        let shadow = egui::epaint::Shadow { offset: [0, (4.0 + 10.0 * k) as i8], blur: (8.0 + 14.0 * k) as u8, spread: 0, color: Color32::from_black_alpha((128.0 - 51.0 * k) as u8) };
        p.add(shadow.as_shape(rect, radius));
        p.rect_filled(rect, radius, w::mix(hex(0x313d53), hex(0x6278a3), k));
        let art: Vec<AppId> = {
            let mut most: Vec<&&Game> = games.iter().collect();
            most.sort_by_key(|g| std::cmp::Reverse(g.minutes));
            most.into_iter().take(13).map(|g| g.id).collect()
        };
        let pictures: Vec<String> = art.iter().map(|id| props::capsule_for(*id, &ctx.local.steam_root, ctx.state.steam_id, &ctx.local.accounts)).collect();
        collage(ui, rect.shrink(2.0), &pictures, k, shelf);
        if held {
            p.add(cover::drop_frame(rect, over, 5.0));
        }
        let (text, spacing) = match size {
            _ if shelf => (if size == Size::Small { 10.0 } else { 13.0 }, if size == Size::Small { 1.0 } else { 2.0 }),
            Size::Small => (12.0, 1.0),
            Size::Medium => (14.0, 2.0),
            Size::Large => (18.0, 2.0),
        };
        let below = tile_name(ui, rect, rect.bottom() - 28.0 - text * 1.4, &name, w::font_medium(text), spacing).max;
        s::line(p, pos2(rect.center().x, below), Align::Center, &count, w::font(text.min(16.0)), Color32::from_white_alpha(170));
        s::focus(ui, &resp, rect, radius);
        let dynamic = self.collections[index].dynamic.is_some();
        if dynamic {
            let mark = Rect::from_min_size(rect.max - vec2(34.0, 34.0), Vec2::splat(24.0));
            p.rect_filled(mark, CornerRadius::same(4), Color32::from_black_alpha(0x77));
            glyphs::paint(ui, mark, glyphs::DYNAMIC, Color32::WHITE);
            ui.interact(mark, resp.id.with("dynamic"), Sense::hover()).on_hover_text(t!("Dynamic Collection"));
        }

        let (mut edit, mut rename, mut remove) = (false, false, false);
        resp.context_menu(|ui| {
            let filters = dynamic.then_some((t!("Edit collection filters"), &mut edit));
            for (label, chosen) in filters.into_iter().chain([(t!("Rename Collection|steam"), &mut rename), (t!("Remove collection"), &mut remove)]) {
                if s::menu_item(ui, label).clicked() {
                    *chosen = true;
                    ui.close();
                }
            }
        });
        if let Some(game) = dropped {
            self.drop_into(Some(index), game, ctx);
        }
        if edit {
            self.steam.collections.editing = true;
            self.collections_view = Some(CollectionsView::Detail(index));
        } else if remove {
            self.steam.side.removing = self.collections.get(index).map(collection_key);
        } else if rename {
            // Steam goes to the page of the collection and changes the name there.
            self.steam.collections.renaming = Some(Renaming::new(ui, &self.collections[index]));
            self.collections_view = Some(CollectionsView::Detail(index));
        } else if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
            self.steam.collections.renaming = None;
            self.collections_view = Some(CollectionsView::Detail(index));
        }
    }

    /// One collection, by its place in `Library::collections`.
    pub(crate) fn steam_collection(&mut self, index: usize, ui: &mut Ui, t: &Theme, ctx: &mut Ctx) -> bool {
        let Some(collection) = self.collections.get(index) else {
            self.collections_view = Some(CollectionsView::Overview);
            return true;
        };
        let (name, ids) = (collection.name.clone(), collection.games.clone());
        let mut stock = self.steam_stock(ctx);
        stock.retain(|g| ids.contains(&g.id));
        self.steam_list(ui, t, ctx, &name, &stock, Some(index));
        self.steam_freeze_dialog(ui);
        true
    }

    /// The games the player has hidden.
    pub(crate) fn steam_hidden_games(&mut self, ui: &mut Ui, t: &Theme, ctx: &mut Ctx) -> bool {
        let stock = self.steam_stock(ctx);
        self.steam_list(ui, t, ctx, t!("Hidden|steam"), &stock, None);
        true
    }

    /// The soundtracks of the account.
    pub(crate) fn steam_soundtracks(&mut self, ui: &mut Ui, t: &Theme, ctx: &mut Ctx) -> bool {
        let stock = self.steam_stock(ctx);
        self.steam_list(ui, t, ctx, t!("Soundtracks|steam"), &stock, None);
        true
    }

    /// The page of a list of games: its name, the order, and the covers under
    /// a title for each group of that order. `index`: a collection of the player.
    fn steam_list(&mut self, ui: &mut Ui, t: &Theme, ctx: &mut Ctx, name: &str, stock: &[Game], index: Option<usize>) {
        let page = ui.max_rect();
        let size = Size::of(page.size());
        backdrop(ui, page);
        let held = index.is_some_and(|i| self.takes_dragged(Some(i)));
        let (over, dropped) = if held { self.check_drop_on_rect(ui, page) } else { (false, None) };
        if held {
            ui.painter().add(cover::drop_frame(page.with_max_x(page.right() - 12.0), over, 10.0));
        }
        let order = self.steam.home.saved.order;
        let mut games: Vec<&Game> = stock.iter().filter(|g| g.listed).collect();
        order.sort(&mut games);
        // Each collection keeps the place it was scrolled to.
        let key = index.map_or_else(|| name.to_owned(), |i| collection_key(&self.collections[i]));
        self.steam_know(order, ctx);
        scroll_page(ui, &key, 1000.0, |ui| {
            let (head, _) = ui.allocate_exact_size(vec2(ui.available_width(), 54.0), Sense::hover());
            let (left, right) = (head.left() + 26.0, head.right() - 26.0);
            let count = if games.len() == stock.len() { format!("({})", games.len()) } else { format!("({}/{})", games.len(), stock.len()) };
            self.steam_list_title(ui, Rect::from_min_max(pos2(left, head.top() + 26.0), pos2(right, head.top() + 54.0)), name, &count, index, stock.len() - games.len());
            let dynamic = index.filter(|i| self.collections[*i].dynamic.is_some());
            if let Some(i) = dynamic {
                self.steam_filter_rows(ui, ctx, egui::Rangef::new(left, right), i);
            }
            let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 50.0), Sense::hover());
            let y = row.top() + 34.0;
            let (_, picked) = sort_by(ui, ui.scope_id().with("steam-list"), pos2(left, y), order);
            if let Some(order) = picked {
                self.steam.home.saved.order = order;
            }
            if self.steam.kept.ready {
                let words = s::capitals(ui.painter(), t!("Showing ready to play only"), s::font_light(12.0), 1.0, hex(0x09b9ff));
                s::galley(ui.painter(), pos2(right - 20.0, y), Align::Max, words, hex(0x09b9ff));
            }
            if games.is_empty() {
                let gap = dynamic.and_then(|i| self.filter_gap(i, ctx.state));
                let words = match (index, stock.len()) {
                    (Some(_), 0) if gap.is_some() => gap.unwrap_or_default().to_owned(),
                    (Some(_), 0) if dynamic.is_some() => format!("{}\n{}", t!("No games match this filter!"), t!("Try other filters, or drag the games you want here.")),
                    (Some(_), 0) => t!("Drop games here to add them to this collection.|steam").to_string(),
                    (_, 0) => t!("Nothing to see here").to_string(),
                    (_, 1) => t!("The view filter hides {n} game of this collection.", n = 1),
                    (_, n) => t!("The view filter hides {n} games of this collection.", n = n),
                };
                let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 76.0), Sense::hover());
                let color = Color32::from_white_alpha(204);
                let mut y = row.center().y;
                for words in words.lines() {
                    // The longest of them does not fit into one line of a small window.
                    let words = ui.painter().layout(words.to_owned(), w::font(14.0), color, row.width() - 52.0);
                    let lines = words.rows.len();
                    s::galley(ui.painter(), pos2(row.center().x, y), Align::Center, words, color);
                    y += 25.0 * lines as f32;
                }
                return;
            }
            let cell = if self.soundtracks_only && index.is_none() { Vec2::splat(size.cover().x) } else { size.cover() };
            let column = egui::Rangef::new(left + 8.0, right - 8.0);
            let mut from = 0;
            while from < games.len() {
                let group = group_name(games[from], order);
                let to = from + games[from..].iter().take_while(|g| group_name(g, order) == group).count();
                let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), if group.is_empty() { 27.0 } else { 41.0 }), Sense::hover());
                let y = row.bottom() - if group.is_empty() { 10.0 } else { 17.0 };
                let title = s::capitals(ui.painter(), &group, s::font_light(12.0), 2.0, Color32::from_white_alpha(153));
                let end = s::galley(ui.painter(), pos2(left, y), Align::Min, title, Color32::from_white_alpha(153)).right();
                rule(ui, end + 10.0, right, y, Color32::from_rgba_unmultiplied(0x7e, 0x66, 0x66, 0x33));
                self.steam_grid(ui, t, ctx, cell, column, &games[from..to], usize::MAX, order);
                ui.add_space(44.0);
                from = to;
            }
        });
        if let (Some(i), Some(game)) = (index, dropped) {
            self.drop_into(Some(i), game, ctx);
        }
    }

    /// Take the name that was typed. An empty one changes nothing.
    fn steam_rename(&mut self) {
        let Some(Renaming { key, text, .. }) = self.steam.collections.renaming.take() else { return };
        let Some(i) = self.collections.iter().position(|c| collection_key(c) == key) else { return };
        let name = text.trim().to_owned();
        if name.is_empty() || name == self.collections[i].name {
            return;
        }
        if super::dialogs::is_steams_own(&name) {
            // The dialog says so.
            self.naming = Some(Naming { index: Some(i), name, taken: true, ..Default::default() });
        } else {
            self.collections[i].name = name;
        }
    }

    /// Called at the end of every picture: when the page with the field is no
    /// longer there, its name is taken, as after a click elsewhere.
    pub(crate) fn steam_end_renaming(&mut self, ui: &Ui) {
        // The in-game overlay has the library too, in pictures of its own.
        let left = |r: &Renaming| r.drawn.0 == *ui.ctx() && r.drawn.1 < ui.ctx().cumulative_pass_nr();
        if self.steam.collections.renaming.as_ref().is_some_and(left) {
            self.steam_rename();
        }
    }

    /// The first row of such a page. The pencil turns the name into a field.
    fn steam_list_title(&mut self, ui: &mut Ui, row: Rect, name: &str, count: &str, index: Option<usize>, unlisted: usize) {
        let y = row.center().y;
        let color = hex(0xd3d3d3);
        let mut x = row.left();
        let id = ui.scope_id().with("steam-list-title");
        let key = index.map(|i| collection_key(&self.collections[i]));
        if let Some(renaming) = self.steam.collections.renaming.as_mut().filter(|r| Some(&r.key) == key.as_ref()) {
            renaming.drawn = (ui.ctx().clone(), ui.ctx().cumulative_pass_nr());
            let field = Rect::from_min_size(row.min - vec2(8.0, 0.0), vec2(340.0, 28.0));
            ui.painter().rect_filled(field, CornerRadius::same(3), Color32::from_black_alpha(64));
            let edit = egui::TextEdit::singleline(&mut renaming.text).id(id.with("field")).char_limit(super::dialogs::LONGEST_NAME).font(w::font(16.0)).text_color(Color32::WHITE).frame(egui::Frame::NONE).margin(Margin::ZERO).align(Align2::LEFT_CENTER);
            // In a ui of its own: the covers under the title stay where they are.
            let inside = field.shrink2(vec2(8.0, 0.0));
            let resp = ui.new_child(egui::UiBuilder::new().max_rect(inside)).put(inside, edit).with_edit_menu();
            w::autofocus(&resp, true);
            let cross = Rect::from_center_size(pos2(field.right() + 17.0, y), Vec2::splat(18.0));
            let cancel = ui.interact(cross, id.with("cancel"), Sense::click());
            cancel.widget_info(|| WidgetInfo::labeled(Role::Button, true, t!("Cancel")));
            glyphs::paint(ui, cross.shrink(1.0), glyphs::CLOSE, if cancel.hovered() { Color32::WHITE } else { hex(0xa9a9a9) });
            let back = cancel.on_hover_cursor(egui::CursorIcon::PointingHand).contains_pointer() && ui.input(|i| i.pointer.any_pressed()) || ui.input(|i| i.key_pressed(egui::Key::Escape));
            // Like Steam, a click elsewhere keeps the name.
            if back {
                self.steam.collections.renaming = None;
            } else if resp.lost_focus() {
                self.steam_rename();
            }
            x = cross.right();
        } else {
            // A long name leaves room for the pencil and the count.
            let format = egui::TextFormat { extra_letter_spacing: 2.0, ..egui::TextFormat::simple(s::font_light(16.0), color) };
            let count = ui.painter().layout_no_wrap(count.to_owned(), w::font(14.0), color).size().x;
            let title = cut(ui.painter(), &name.to_uppercase(), format, row.width() - 26.0 - 8.0 - count);
            let elided = title.elided;
            let spot = s::galley(ui.painter(), pos2(x, y), Align::Min, title, color);
            if elided {
                ui.interact(spot, id.with("name"), Sense::hover()).on_hover_text(name);
            }
            x = spot.right();
            if let Some(i) = index {
                let pencil = Rect::from_center_size(pos2(x + 17.0, y), Vec2::splat(18.0));
                let resp = ui.interact(pencil, id.with("rename"), Sense::click());
                resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, t!("Rename Collection|steam")));
                glyphs::paint(ui, pencil.shrink(1.0), glyphs::PENCIL, if resp.hovered() { Color32::WHITE } else { hex(0xa9a9a9) });
                s::focus(ui, &resp, pencil, SQUARE);
                x = pencil.right();
                if resp.on_hover_text(t!("Rename Collection|steam")).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                    self.steam.collections.renaming = Some(Renaming::new(ui, &self.collections[i]));
                }
            }
        }
        let spot = s::line(ui.painter(), pos2(x + 8.0, y), Align::Min, count, w::font(14.0), hex(0x696969));
        if unlisted > 0 {
            ui.interact(spot, id.with("count"), Sense::hover()).on_hover_text(t!("Your view filter hides {n}", n = unlisted));
        }
        let end = match index.filter(|i| self.collections[*i].dynamic.is_some()) {
            Some(_) => self.steam_filters_button(ui, row),
            None => row.right(),
        };
        rule(ui, spot.right() + 16.0, end, y, Color32::from_white_alpha(51));
    }

    /// "Dynamic Collection" at the end of the title, which shows the filters to
    /// change them. Returns where it begins.
    fn steam_filters_button(&mut self, ui: &Ui, row: Rect) -> f32 {
        let y = row.center().y;
        let text = s::capitals(ui.painter(), t!("Dynamic Collection"), w::font(16.0), 2.0, Color32::PLACEHOLDER);
        let width = (8.0 + 28.0 + text.size().x + 26.0 + 8.0).round();
        let rect = Rect::from_min_max(pos2(row.right() - width, y - 13.0), pos2(row.right(), y + 13.0));
        let resp = ui.interact(rect, ui.scope_id().with("steam-edit-filters"), Sense::click());
        resp.widget_info(|| WidgetInfo::selected(Role::Button, true, self.steam.collections.editing, t!("Edit collection filters")));
        let lit = resp.hovered();
        let color = |rest| if lit { Color32::WHITE } else { rest };
        if lit {
            ui.painter().rect_filled(rect, CornerRadius::same(2), Color32::from_white_alpha(34));
        }
        glyphs::paint(ui, Rect::from_center_size(pos2(rect.left() + 19.0, y), Vec2::splat(22.0)), glyphs::DYNAMIC, color(hex(0x55aaff)));
        s::galley(ui.painter(), pos2(rect.left() + 36.0, y), Align::Min, text, color(hex(0xd3d3d3)));
        glyphs::paint(ui, Rect::from_center_size(pos2(rect.right() - 17.0, y), Vec2::splat(16.0)), glyphs::PENCIL, color(hex(0xa9a9a9)));
        s::focus(ui, &resp, rect, CornerRadius::same(2));
        if s::tip_under(resp, t!("Edit collection filters")).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
            self.steam.collections.editing = !self.steam.collections.editing;
        }
        rect.left()
    }

    /// Under the title of a dynamic collection: its filters, the games put in
    /// and taken out by hand and, while it is edited, the panel of the filters.
    fn steam_filter_rows(&mut self, ui: &mut Ui, ctx: &Ctx, side: egui::Rangef, index: usize) {
        let Some(d) = self.collections[index].dynamic.clone() else { return };
        // Without rules the filter is of a later version of Steam: it is not changed here.
        let rules = Rules::read(&d.steam.filter);
        // A snapshot of a list with a gap would take games out of the one in Steam.
        let gap = self.filter_gap(index, ctx.state);
        let editing = self.steam.collections.editing;
        let top = ui.cursor().top();
        let label = s::capitals(ui.painter(), t!("Snapshot"), w::font(14.0), 0.0, Color32::PLACEHOLDER);
        let freeze = Rect::from_min_size(pos2(side.max - label.size().x - 16.0, top + 2.0), vec2(label.size().x + 16.0, 23.0));

        let room = Rect::from_min_max(pos2(side.min, top), pos2(if editing { freeze.left() - 12.0 } else { side.max } - 24.0, top + 30.0));
        let mut row = Chips::new(room);
        let mut part = ui.new_child(egui::UiBuilder::new().id_salt("steam-rules").max_rect(room));
        // They are paler while they cannot be changed.
        part.set_opacity(if editing { 1.0 } else { 0.75 });
        let plain = ChipLook { fill: filter::ON, ..Default::default() };
        if let Some(text) = rules.as_ref().map(Rules::text).filter(|t| !t.is_empty()) {
            row.add(&mut part, "steam-rules-text", &t!("Contains “{text}”", text = text), &plain);
        }
        if rules.is_none() {
            let (chip, _) = row.add(&mut part, "steam-rules-later", t!("Unknown|filter"), &plain);
            s::tip_under(chip, t!("This filter is of a newer version of Steam. Aurora keeps it as it is and shows only the games you added."));
        }
        let before: Vec<Choice> = rules.as_ref().map(Rules::sorted).unwrap_or_default();
        let mut choices = before.clone();
        if let Some(off) = self.choice_chips(&mut part, ctx, &mut row, &before, editing) {
            choices.retain(|c| *c != off);
        }
        // The games: those put in always, those taken out one by one only while it is edited.
        let taken = Color32::from_rgba_unmultiplied(0x55, 0x06, 0x06, 0x66);
        let mut undone = None;
        let shown = [(false, &d.added), (true, &d.steam.removed)].into_iter().filter(|(removed, _)| editing || !removed);
        for (removed, id) in shown.flat_map(|(removed, games)| games.iter().map(move |id| (removed, *id))) {
            let app = ctx.state.apps.as_ref().and_then(|apps| apps.get(&id));
            let name = app.map_or_else(|| t!("Unknown App {id}", id = id), |a| a.name.clone());
            let icon = app.and_then(|a| a.icon.as_deref()).map(|hash| art::icon(id, hash));
            let look = ChipLook { fill: if removed { taken } else { filter::ON }, faces: icon.into_iter().chain([art::header(id)]).collect(), of_game: true, removed, cross: editing };
            let (chip, off) = row.add(&mut part, ("steam-by-hand", removed, id), &name, &look);
            s::tip_under(chip, if removed { t!("You took this game out of the collection.") } else { t!("You put this game in the collection yourself.") });
            if off {
                undone = Some((removed, id));
            }
        }
        let gone = d.steam.removed.len();
        if !editing && gone > 0 {
            let look = ChipLook { fill: taken, removed: true, ..Default::default() };
            let (chip, _) = row.add(&mut part, "steam-removed", &t!("{n} removed", n = gone), &look);
            s::tip_under(chip, &t!("Games that you took out of the collection: {n}.", n = gone));
        }
        ui.add_space(if !row.is_empty() { row.height() } else if editing { 27.0 } else { 4.0 });

        if editing {
            let live = gap.is_none();
            let resp = ui.interact(freeze, ui.scope_id().with("steam-freeze"), if live { Sense::click() } else { Sense::hover() });
            resp.widget_info(|| WidgetInfo::labeled(Role::Button, live, t!("Snapshot")));
            let color = hex(0xd3d3d3).gamma_multiply(if live { 1.0 } else { 0.4 });
            let fill = if live && resp.hovered() { Color32::from_rgba_unmultiplied(0xcd, 0xd5, 0xe2, 0x42) } else { Color32::from_rgba_unmultiplied(0xd3, 0xd8, 0xe0, 0x24) };
            ui.painter().rect_filled(freeze, CornerRadius::same(4), fill);
            s::galley(ui.painter(), freeze.center(), Align::Center, label, color);
            s::focus(ui, &resp, freeze, CornerRadius::same(4));
            let resp = s::tip_under(resp, gap.unwrap_or(t!("Turn this into a simple collection that keeps the games it holds right now.")));
            if live && resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                self.steam.collections.freezing = Some(collection_key(&self.collections[index]));
            }
            if rules.is_some() {
                let inside = Rect::from_min_max(pos2(side.min + 24.0, ui.cursor().top() + 12.0), pos2(side.max - 24.0, ui.max_rect().bottom()));
                let mut panel = ui.new_child(egui::UiBuilder::new().id_salt("steam-filters-page").max_rect(inside));
                self.edit_choices(&mut panel, ctx, &mut choices);
                ui.add_space(panel.min_rect().height() + 24.0);
            }
        }

        let Some(d) = &mut self.collections[index].dynamic else { return };
        let mut changed = filter::store(&mut d.steam.filter, &before, &choices);
        if let Some((removed, id)) = undone {
            changed |= if removed { d.steam.removed.remove(&id) } else { d.added.remove(&id) };
        }
        if changed {
            self.steam.refill();
            ui.ctx().request_repaint();
        }
    }

    /// Why a dynamic collection may not hold all its games here, if so.
    fn filter_gap(&self, index: usize, state: &client::State) -> Option<&'static str> {
        Rules::gap(&self.collections.get(index)?.dynamic.as_ref()?.steam.filter, state)
    }

    /// "Snapshot": the filter goes, the games stay.
    fn steam_freeze_dialog(&mut self, ui: &Ui) {
        let Some(key) = &self.steam.collections.freezing else { return };
        let Some(c) = self.collections.iter_mut().find(|c| collection_key(c) == *key) else {
            self.steam.collections.freezing = None;
            return;
        };
        let modal = w::modal(ui.ctx(), Id::unique("steam-freeze")).show(ui.ctx(), |ui| {
            ui.set_width(s::dialog_width(ui.ctx(), 500.0));
            ui.spacing_mut().item_spacing.y = 0.0;
            s::dialog_title(ui, t!("Snapshot Collection"), true);
            s::dialog_text(ui, t!("Convert this collection? Games that you add to your library later won't join it on their own, even when they match its filters."));
            s::dialog_buttons(ui, &[(t!("OK"), s::Look::Red, true), (t!("Cancel"), s::Look::Grey, true)])
        });
        if modal.inner == Some(0) {
            c.dynamic = None;
        }
        if modal.inner.is_some() || modal.should_close() {
            self.steam.collections.freezing = None;
        }
    }
}

/// The title over the games that belong together in an order. By name and by
/// most others there are none.
fn group_name(game: &Game, order: Order) -> String {
    const GB: u64 = 1 << 30;
    let name = match order {
        Order::Hours => match game.minutes {
            6000.. => t!("Over 100 Hours"),
            3600.. => t!("Over 60 Hours"),
            2400.. => t!("Over 40 Hours"),
            1200.. => t!("Over 20 Hours"),
            600.. => t!("Over 10 Hours"),
            60.. => t!("Over 1 Hour"),
            1.. => t!("Under 1 Hour"),
            0 => t!("Unplayed|steam"),
        },
        Order::Size => match game.size {
            n if n > 100 * GB => t!("Greater than 100GB"),
            n if n > 50 * GB => t!("Greater than 50GB"),
            n if n > 20 * GB => t!("Greater than 20GB"),
            1.. => t!("Less than 20GB"),
            0 if game.installed => t!("No Size"),
            0 => t!("Not Installed|steam"),
        },
        Order::Played => return super::home::played_group(game.played),
        Order::Released if game.released == 0 => t!("Unknown|steam"),
        Order::Released => return ui::calendar_date(game.released).0.to_string(),
        Order::Metacritic => match game.metacritic {
            Some(90..) => t!("Over 90"),
            Some(80..) => t!("Over 80"),
            Some(70..) => t!("Over 70"),
            Some(50..) => t!("Over 50"),
            _ => t!("Everything Else"),
        },
        Order::Reviews => match game.reviews.0 {
            1 => t!("Overwhelmingly Negative"),
            2 => t!("Very Negative"),
            3 => t!("Negative"),
            4 => t!("Mostly Negative"),
            5 => t!("Mixed"),
            6 => t!("Mostly Positive"),
            7 => t!("Positive"),
            8 => t!("Very Positive"),
            9 => t!("Overwhelmingly Positive"),
            _ => t!("No Review Score"),
        },
        _ => "",
    };
    name.to_owned()
}

/// The name of a tile in capitals, centered on `y`, in as many lines as it
/// needs: from its top to where the line under it goes.
fn tile_name(ui: &Ui, rect: Rect, y: f32, name: &str, font: egui::FontId, spacing: f32) -> egui::Rangef {
    let size = font.size;
    let format = egui::TextFormat { extra_letter_spacing: spacing, line_height: Some(size * 1.4), ..egui::TextFormat::simple(font, Color32::WHITE) };
    let mut job = egui::text::LayoutJob::single_section(name.to_uppercase(), format);
    job.wrap.max_width = rect.width() - 40.0;
    job.halign = Align::Center;
    let text = ui.painter().layout_job(job);
    // More lines grow upwards, at most to the top of the tile.
    let p = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
    let at = pos2(rect.center().x, y - 1.0 + size * 0.7 - text.size().y);
    // A soft shadow: the same letters in black, a little to every side.
    for (dx, dy) in [(1.0, 0.0), (0.0, 1.0), (2.0, 1.0), (1.0, 2.0)] {
        p.galley_with_override_text_color(at + vec2(dx, dy), text.clone(), Color32::from_black_alpha(56));
    }
    p.galley(at, text, Color32::WHITE);
    egui::Rangef::new(at.y, y + size * 1.4)
}

/// Covers that lean into a tile: Steam lays them out in rows, turns the whole
/// by 35 degrees and tips it back, and lets the middle fade.
fn collage(ui: &Ui, tile: Rect, pictures: &[String], k: f32, shelf: bool) {
    if pictures.is_empty() {
        return;
    }
    let p = ui.painter().with_clip_rect(tile.intersect(ui.clip_rect()));
    // Its own cover, blurred, colors the tile. Steam blends only the hue in.
    if let Some(soft) = w::blurred_texture(ui, &pictures[0], tile.size()) {
        let whole = tile.expand2(tile.size() * 0.2);
        p.add(cover::bent(soft, w::cover_uv(soft.size, whole.size()), whole, [1, 1], |q| q, |_| Color32::WHITE.gamma_multiply(0.35)));
    }
    let width = match pictures.len() {
        1 => 160.0,
        2 => 120.0,
        3 | 4 => 100.0,
        5..=7 => 90.0,
        _ => 60.0,
    };
    let (cell, margin) = (vec2(width, width * 1.5), 8.0);
    let step = cell + Vec2::splat(2.0 * margin);
    let frame = tile.expand2(tile.size() * vec2(0.55, 0.33));
    let per_row = ((frame.width() / step.x).floor() as usize).clamp(1, pictures.len());
    let rows = pictures.len().div_ceil(per_row);
    let block = vec2(step.x * per_row as f32, step.y * rows as f32);
    // On a shelf the turn is around a point near the top of the covers.
    let pivot = if shelf { vec2(0.0, -0.35 * block.y) } else { Vec2::ZERO };
    let at = |q: Pos2| frame.center() + cover::turned(q.to_vec2() - pivot, [20.0, 20.0, -35.0], 10.0 * k, 1000.0) + pivot;
    let fade = |q: Pos2| {
        let y = (q.y - frame.top()) / frame.height();
        let a = match y {
            ..0.33 => 1.0,
            ..0.58 => egui::lerp(1.0..=0.1, (y - 0.33) / 0.25),
            ..0.7 => 0.1,
            _ => egui::lerp(0.1..=0.8, ((y - 0.7) / 0.3).min(1.0)),
        };
        Color32::WHITE.gamma_multiply(a)
    };
    for (i, url) in pictures.iter().enumerate() {
        let (_, Some(texture)) = w::first_texture(ui, &[url], cell) else { continue };
        let row = i / per_row;
        let in_row = (pictures.len() - row * per_row).min(per_row);
        let x = -step.x * in_row as f32 / 2.0 + step.x * (i % per_row) as f32 + margin;
        let rect = Rect::from_min_size(pos2(x, -block.y / 2.0 + step.y * row as f32 + margin), cell);
        let edge = [rect.left_top(), rect.right_top(), rect.right_bottom(), rect.left_bottom()].map(at);
        for part in [0.5, 1.0] {
            let shadow = edge.map(|c| c + vec2(-8.0 - 4.0 * k, 14.0 + 4.0 * k) * part);
            p.add(Shape::convex_polygon(shadow.to_vec(), Color32::from_black_alpha(26), Stroke::NONE));
        }
        p.add(cover::bent(texture, w::cover_uv(texture.size, cell), rect, [4, 6], at, fade));
        // Light on the edges at the top and at the right, a dark frame at the others.
        for (j, (line, color)) in [(1.0, Color32::from_white_alpha(68)), (1.0, Color32::from_white_alpha(68)), (3.0, hex(0x161616)), (3.0, hex(0x161616))].into_iter().enumerate() {
            let (a, b) = (edge[j], edge[(j + 1) % 4]);
            for part in 0..6 {
                let along = |n: i32| a + (b - a) * (n as f32 / 6.0);
                let (from, to) = (along(part), along(part + 1));
                let seen = f32::from(fade(from + (to - from) * 0.5).a()) / 255.0;
                p.line_segment([from, to], Stroke::new(line, color.gamma_multiply(seen)));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::bench::Bench;
    use super::*;

    fn bench() -> Bench {
        let mut bench = Bench::new(&[(1, 7000, 0), (2, 90, 0), (3, 0, 0), (4, 0, 0)], 2);
        bench.library.collections = vec![Collection { name: "Co-op".into(), games: [1, 2, 3].into(), steam_id: None, ..Default::default() }];
        bench
    }

    #[test]
    fn the_collections_have_the_places_of_the_steam_client() {
        let mut bench = bench();
        bench.library.collections_view = Some(CollectionsView::Overview);
        bench.frame(vec![]);
        let page = bench.frame(vec![]);
        let title = page.text("YOUR COLLECTIONS");
        assert!((title.left() - 25.0).abs() < 1.5 && (title.center().y - 36.0).abs() < 2.0, "{title:?}");
        // Tiles of 175 with 18 between them, 64 under the top of the page.
        let tile = Rect::from_min_size(pos2(25.0 + 175.0 + 18.0, 64.0), Vec2::splat(175.0));
        assert!(page.rects.iter().any(|r| *r == (tile, hex(0x313d53))), "{:?}", page.rects);
        assert!(page.has("( 3 )") && page.has("CREATE A NEW COLLECTION"));

        bench.click(tile.center());
        assert_eq!(bench.library.collections_view, Some(CollectionsView::Detail(0)));
        assert!(bench.frame(vec![]).has("CO-OP"));
    }

    #[test]
    fn a_list_has_a_title_for_every_group_of_its_order() {
        let mut bench = bench();
        bench.library.collections_view = Some(CollectionsView::Detail(0));
        bench.library.steam.home.saved.order = Order::Hours;
        bench.frame(vec![]);
        let page = bench.frame(vec![]);
        let at = |text: &str| page.text(text).center().y;
        assert!(at("OVER 100 HOURS") < at("OVER 1 HOUR") && at("OVER 1 HOUR") < at("UNPLAYED"));
        // Each group: 41 for its title, one row of 255, and 44 of space.
        assert!((at("OVER 1 HOUR") - at("OVER 100 HOURS") - 340.0).abs() < 1.0);
        assert!(page.has("(3)"));
    }

    #[test]
    fn hidden_games_are_only_on_their_own_page() {
        let mut bench = bench();
        bench.library.hidden.insert(3);
        assert_eq!(bench.with(|library, ctx| library.steam_stock(ctx).len()), 3);
        bench.library.hidden_only = true;
        bench.frame(vec![]);
        let page = bench.frame(vec![]);
        assert!(page.has("HIDDEN") && page.has("(1)"));
        // The filters of the column do not count for what a page is about.
        bench.library.steam.kept.ready = true;
        let page = bench.frame(vec![]);
        assert!(page.has("(0/1)"));
    }

    #[test]
    fn programs_and_tools_have_a_place_in_their_collection_and_on_the_hidden_page() {
        let mut bench = Bench::new(&[(1, 60, 0), (2, 60, 0), (3, 60, 0), (4, 60, 0)], 1);
        for (id, kind) in [(2, "application"), (3, "tool"), (4, "music")] {
            bench.state.apps.as_mut().unwrap().get_mut(&id).unwrap().kind = kind.into();
        }
        bench.library.collections = vec![Collection { name: "Co-op".into(), games: [1, 2, 3, 4].into(), steam_id: None, ..Default::default() }];
        let counts = |bench: &mut Bench| {
            bench.frame(vec![]);
            bench.frame(vec![]).texts.into_iter().map(|t| t.1).filter(|t| t.starts_with('(')).collect::<Vec<_>>()
        };
        bench.library.collections_view = Some(CollectionsView::Detail(0));
        assert_eq!(counts(&mut bench), ["(2/3)"], "the column lists games and programs, and counts tools only when it lists them");
        bench.library.steam.kept.kinds.clear();
        assert_eq!(counts(&mut bench), ["(4)"], "no choice of types is all of them");
        bench.library.steam.kept.kinds.insert(side::Kind::Software);
        assert_eq!(counts(&mut bench), ["(1/3)"]);

        // The hidden page goes by no type.
        bench.library.hidden = [2, 3, 4].into();
        bench.library.collections_view = None;
        bench.library.hidden_only = true;
        assert_eq!(counts(&mut bench), ["(3)"]);
        // A collection that is opened from there shows its own games.
        bench.library.steam.kept.kinds.clear();
        bench.library.collections_view = Some(CollectionsView::Detail(0));
        assert_eq!(counts(&mut bench), ["(1)"]);
    }

    #[test]
    fn the_first_tile_asks_for_the_games_that_are_picked() {
        let mut bench = bench();
        bench.library.collections_view = Some(CollectionsView::Overview);
        (bench.column, bench.size) = (true, vec2(1266.0, 1256.0));
        bench.frame(vec![]);
        let page = bench.frame(vec![]);
        assert!(page.has("CREATE A NEW COLLECTION") && !page.has("DROP GAMES HERE TO START A NEW COLLECTION"));
        bench.frame(vec![egui::Event::ModifiersChanged(egui::Modifiers::COMMAND)]);
        bench.click(page.text("Game 1").center());
        let page = bench.frame(vec![egui::Event::ModifiersChanged(egui::Modifiers::NONE)]);
        assert!(page.has("DROP GAMES HERE TO START A NEW COLLECTION") && !page.has("CREATE A NEW COLLECTION"));
    }

    #[test]
    fn a_collection_can_be_removed_from_its_tile_on_the_home_page() {
        let mut bench = bench();
        bench.library.collections = ["Co-op", "RPG"].map(|name| Collection { name: name.into(), games: [1].into(), steam_id: Some(format!("uc-{name}")), ..Default::default() }).into();
        bench.library.steam.home.saved = serde_json::from_str(r#"{"shelves":[{"id":1,"show":"Collections"}]}"#).unwrap();
        bench.column = true;
        bench.size = vec2(1266.0, 1256.0);
        bench.frame(vec![]);
        let page = bench.frame(vec![]);
        let menu = bench.click_with(egui::PointerButton::Secondary, page.text("RPG").center());
        bench.click(menu.text("Remove collection").center());
        // The question goes by the collection, not by its place in the list.
        bench.library.collections.swap(0, 1);
        let page = bench.frame(vec![]);
        assert_eq!(bench.library.collections.len(), 2, "nothing happens before the answer");
        bench.click(page.text("Remove").center());
        assert_eq!(bench.library.collections.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["Co-op"]);
    }

    /// The first collection is dynamic: all that was played, without game 2 and with game 4.
    fn dynamic() -> Bench {
        let mut bench = bench();
        let mut spec = filter::blank();
        spec["filterGroups"][1]["rgOptions"] = serde_json::json!([3]);
        let steam = client::collections::Dynamic { filter: spec, removed: [2].into() };
        bench.library.collections[0] = Collection { name: "Played".into(), dynamic: Some(Dynamic { added: [4].into(), steam }), ..Default::default() };
        bench.library.collections_view = Some(CollectionsView::Detail(0));
        bench
    }

    /// Two frames, with the collections filled before each.
    fn shown(bench: &mut Bench) -> super::super::bench::Painted {
        bench.with(|library, ctx| library.tick(ctx));
        bench.frame(vec![]);
        bench.with(|library, ctx| library.tick(ctx));
        bench.frame(vec![])
    }

    #[test]
    fn a_dynamic_collection_is_changed_on_its_page() {
        let mut bench = dynamic();
        let page = shown(&mut bench);
        assert_eq!(bench.library.collections[0].games, [1, 4].into());
        assert!(page.has("DYNAMIC COLLECTION") && page.has("Played") && page.has("1 removed") && !page.has("PLAYERS"));
        // Its button is 26 high and ends with the title.
        assert!((page.text("DYNAMIC COLLECTION").center().y - page.text("PLAYED").center().y).abs() < 2.0);

        bench.click(page.text("DYNAMIC COLLECTION").center());
        let page = shown(&mut bench);
        assert!(page.has("PLAYERS") && page.has("Game 2") && !page.has("LIBRARY FILTERS") && !page.has("Library Filters"));
        // "Unplayed" takes the place of "Played".
        bench.click(page.text("Unplayed").center());
        let page = shown(&mut bench);
        let spec = &bench.library.collections[0].dynamic.as_ref().unwrap().steam.filter;
        assert_eq!(spec["filterGroups"][1]["rgOptions"], serde_json::json!([4]));
        assert_eq!(bench.library.collections[0].games, [3, 4].into());
        // The cross of a game that was taken out brings it back.
        bench.click(pos2(page.text("Game 2").right() + 9.0, page.text("Game 2").center().y));
        shown(&mut bench);
        assert_eq!(bench.library.collections[0].games, [3, 4].into(), "it was played");
        assert!(bench.library.collections[0].dynamic.as_ref().unwrap().steam.removed.is_empty());
        assert!(bench.library.steam.filter.choices.is_empty(), "the filters of the column are others");

        let page = bench.click(page.text("SNAPSHOT").center());
        assert!(bench.library.collections[0].dynamic.is_some(), "nothing happens before the answer");
        bench.click(page.text("OK").center());
        let page = shown(&mut bench);
        assert!(bench.library.collections[0].dynamic.is_none() && !page.has("DYNAMIC COLLECTION"));
        assert_eq!(bench.library.collections[0].games, [3, 4].into());
    }

    #[test]
    fn the_list_of_the_steam_deck_takes_a_rating_for_steamos_out() {
        let mut bench = dynamic();
        bench.library.collections[0].dynamic.as_mut().unwrap().steam.filter["filterGroups"][2]["rgOptions"] = serde_json::json!([24, 10]);
        bench.library.steam.collections.editing = true;
        let page = shown(&mut bench);
        assert!(page.has("Compatible"), "{:?}", page.texts);
        let list = bench.click(page.text("Steam Deck Support").center());
        bench.click(list.text("All Games").center());
        shown(&mut bench);
        let spec = &bench.library.collections[0].dynamic.as_ref().unwrap().steam.filter;
        assert_eq!(spec["filterGroups"][2]["rgOptions"], serde_json::json!([10]));
    }

    #[test]
    fn a_filter_of_a_later_version_is_not_changed() {
        let mut bench = dynamic();
        bench.library.collections[0].dynamic.as_mut().unwrap().steam.filter["nFormatVersion"] = 3.into();
        bench.library.steam.collections.editing = true;
        let page = shown(&mut bench);
        assert!(page.has("Unknown") && !page.has("PLAYERS") && page.has("SNAPSHOT"));
    }

    #[test]
    fn a_list_that_is_not_complete_cannot_become_a_simple_collection() {
        let friend = 76_561_197_960_265_728 + 100;
        let mut bench = dynamic();
        bench.library.collections[0].dynamic.as_mut().unwrap().added.clear();
        bench.library.steam.collections.editing = true;
        let asks = |bench: &mut Bench, group: usize, number: u32, version: u32| {
            let d = bench.library.collections[0].dynamic.as_mut().unwrap();
            d.steam.filter = filter::blank();
            d.steam.filter["nFormatVersion"] = version.into();
            d.steam.filter["filterGroups"][group]["rgOptions"] = serde_json::json!([number]);
            bench.library.collections[0].games.clear();
            bench.library.steam.refill();
            let page = shown(bench);
            assert!(!page.has("No games match this filter!"), "{group} {number}");
            let page = bench.click(page.text("SNAPSHOT").center());
            page.has("OK")
        };
        // A rating for the Steam Machine, EA Play, a later version, a friend whose games have not come.
        for (group, number, version) in [(2, 29, 2), (5, 4000, 2), (1, 3, 3), (6, 100, 2)] {
            assert!(!asks(&mut bench, group, number, version), "{group} {number}");
            assert!(bench.library.steam.collections.freezing.is_none());
        }
        bench.state.apply(&client::Event::FriendApps { steam_id: friend, result: Ok(vec![3]) });
        assert!(asks(&mut bench, 6, 100, 2), "now it is known what the filter finds");
        assert_eq!(bench.library.collections[0].games, [3].into());
    }

    #[test]
    fn an_empty_dynamic_collection_says_so() {
        let mut bench = dynamic();
        let d = bench.library.collections[0].dynamic.as_mut().unwrap();
        (d.added, d.steam.filter) = (BTreeSet::new(), filter::blank());
        let page = shown(&mut bench);
        assert!(page.has("No games match this filter!") && page.has("Try other filters, or drag the games you want here."));
    }

    #[test]
    fn a_collection_is_renamed_in_place() {
        let mut bench = bench();
        type_more(&mut bench, " 2");
        bench.frame(vec![egui::Event::Key { key: egui::Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() }]);
        bench.frame(vec![]);
        assert_eq!(bench.library.collections[0].name, "Co-op 2");
        assert!(bench.library.steam.collections.renaming.is_none());

        // Steam has a list with this name itself.
        bench.library.collections[0].name = "Recen".into();
        type_more(&mut bench, "t");
        bench.click(pos2(500.0, 900.0));
        assert_eq!(bench.library.collections[0].name, "Recen");
        assert!(bench.library.naming.as_ref().is_some_and(|n| n.taken), "the dialog says why");
    }

    /// Opens the page of the first collection, clicks its pencil and types after the name.
    fn type_more(bench: &mut Bench, more: &str) {
        bench.library.collections_view = Some(CollectionsView::Detail(0));
        bench.frame(vec![]);
        let title = bench.frame(vec![]).text(&bench.library.collections[0].name.to_uppercase());
        bench.click(pos2(title.right() + 17.0, title.center().y));
        bench.frame(vec![egui::Event::Text(more.into())]);
        assert!(bench.frame(vec![]).has(&format!("{}{more}", bench.library.collections[0].name)));
    }

    #[test]
    fn a_name_is_kept_when_its_page_is_left_without_a_click() {
        let mut bench = bench();
        bench.library.collections.push(Collection { name: "RPG".into(), games: [2].into(), steam_id: None, ..Default::default() });
        type_more(&mut bench, " 2");
        bench.library.collections_view = None; // the back button of the mouse
        bench.frame(vec![]);
        assert_eq!(bench.library.collections[0].name, "Co-op 2");
        assert!(bench.library.steam.collections.renaming.is_none());

        // The place in the list now belongs to another collection.
        type_more(&mut bench, " 3");
        bench.library.collections.remove(0);
        bench.frame(vec![]);
        bench.frame(vec![]);
        assert_eq!(bench.library.collections[0].name, "RPG");
        assert!(bench.frame(vec![]).has("RPG"), "no field with the other name");
    }
}
