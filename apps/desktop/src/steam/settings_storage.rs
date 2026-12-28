//! The storage page of the settings: a drive, what fills it, and its games.

use super::*;
use egui::{Id, ScrollArea, Shape, Stroke, Vec2};
use crate::builtin::storage_ui::{Folder, Folders, LibraryDialog, YELLOW};
use local::libraries::Parts;
use model::{AppId, InstalledGame};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use ui::steam_style::{List, Look, hex};

const GAMES: Color32 = s::BLUE;
const DLC: Color32 = hex(0x5340a6);
const WORKSHOP: Color32 = hex(0x59bf40);
const UPDATES: Color32 = hex(0xef806c);
const SHADERS: Color32 = hex(0xad66bb);
const OTHER: Color32 = YELLOW;
const FREE: Color32 = s::MENU;
const VALUE: Color32 = hex(0xb8bcbf);

/// The order of the games.
#[derive(Clone, Copy, PartialEq, Default)]
enum Order {
    Name,
    Played,
    #[default]
    Size,
}

/// What fills a folder, in all and for each game. It is worked out on a thread
/// of its own, which leaves it here.
type Usage = Arc<Mutex<Option<(Parts, HashMap<AppId, Parts>)>>>;

/// What this view remembers between frames.
#[derive(Default)]
pub(super) struct State {
    folders: Folders,
    /// Of the folder on screen, and when it was there. The one before it shows
    /// until then.
    usage: Option<(PathBuf, Option<Instant>, Usage)>,
    known: Option<(PathBuf, Parts, HashMap<AppId, Parts>)>,
    /// The folder on screen.
    folder: PathBuf,
    order: Order,
    /// The game with a tick. shortcut: one at a time, because moving and
    /// removing ask for each game; several need dialogs that take a list.
    ticked: Option<AppId>,
}

fn sort(games: &mut [&InstalledGame], order: Order) {
    match order {
        Order::Name => games.sort_by_cached_key(|g| g.name.to_lowercase()),
        Order::Played => games.sort_by_key(|g| std::cmp::Reverse(g.last_played)),
        Order::Size => games.sort_by_key(|g| std::cmp::Reverse(g.size_on_disk)),
    }
}

/// How wide `bytes` of `total` are on a bar of `width` points.
fn share(bytes: u64, total: u64, width: f32) -> f32 {
    (bytes as f64 / total.max(1) as f64).min(1.0) as f32 * width
}

impl State {
    pub(super) fn show(&mut self, ui: &mut Ui, t: &Theme, ctx: &mut Ctx, dialog: &mut Option<StorageDialog>) {
        let drives = self.folders.get(ctx).to_vec();
        if !ctx.state.moving.is_empty() || ctx.state.restoring.is_some() {
            ui.ctx().request_repaint_after(Duration::from_millis(100));
        }
        let shown = |view: &Self| drives.iter().position(|d| d.path == view.folder).unwrap_or(0);
        let local = ctx.local;
        // Proton and the like take space too.
        let tools = crate::builtin::tools::rows(ui, ctx);
        let mut games = Vec::new();
        if !drives.is_empty() {
            self.folder = drives[shown(self)].path.clone();
            self.choice(ui, ctx, &drives, shown(self));
            // The list may have chosen another one.
            let drive = &drives[shown(self)];
            games = local.games.iter().chain(tools.iter().filter_map(|t| t.installed.as_ref())).filter(|g| g.library == self.folder).collect();
            self.look(ui.ctx());
            self.space(ui, ctx, drive, &games, dialog);
            self.heading(ui, games.len());
            sort(&mut games, self.order);
        }
        // Only the games scroll: what is over them and the two buttons under them stay.
        let page = ui.available_rect_before_wrap();
        let foot = if drives.is_empty() { 0.0 } else { 34.0 + 26.0 };
        // The bar stands at the edge of the window, outside the width of the cards.
        let list = Rect::from_min_max(page.min, pos2(ui.clip_rect().right(), (page.bottom() - foot - 8.0).max(page.top())));
        let mut inner = ui.new_child(egui::UiBuilder::new().id_salt(&self.folder).max_rect(list));
        inner.set_clip_rect(list.intersect(ui.clip_rect()));
        ScrollArea::vertical().auto_shrink(false).show(&mut inner, |ui| {
            ui.set_max_width(page.width());
            if let Some(progress) = &ctx.state.restoring {
                crate::builtin::storage_ui::restore_progress_card(ui, t, ctx, progress);
                s::gap(ui, 12.0);
            }
            if drives.is_empty() && button(ui, t!("No library folders found"), t!("Add a folder to install games into."), t!("Add Drive")) {
                add_library_folder(ctx);
            }
            for game in games {
                self.game(ui, ctx, game);
            }
            ui.add_space(14.0);
            cache(ui);
        });
        if !drives.is_empty() {
            self.actions(ui, ctx, page.with_min_y(page.bottom() - foot), drives.len(), &tools, dialog);
        }
        crate::builtin::tools::confirm_removal(ui.ctx(), t, ctx);
        if let Some(mut open) = dialog.take() {
            if open.show(ui, t, ctx, "settings") {
                *dialog = Some(open);
            } else {
                // It may have changed a name, or what is in a folder.
                self.folders.forget();
                self.usage = None;
            }
        }
    }

    /// Ask what fills the folder on screen, again after a while.
    fn look(&mut self, egui: &egui::Context) {
        if let Some((folder, at, usage)) = &mut self.usage
            && let Some((all, each)) = usage.lock().unwrap().take()
        {
            *at = Some(Instant::now());
            self.known = Some((folder.clone(), all, each));
        }
        // A slow drive may take longer than this for one look.
        let old = |at: &Option<Instant>| at.is_some_and(|at| at.elapsed() > Duration::from_secs(60));
        if self.usage.as_ref().is_none_or(|(folder, at, _)| *folder != self.folder || old(at)) {
            let (usage, folder, egui) = (Usage::default(), self.folder.clone(), egui.clone());
            self.usage = Some((folder.clone(), None, usage.clone()));
            std::thread::spawn(move || {
                *usage.lock().unwrap() = Some(local::libraries::usage(&folder));
                egui.request_repaint();
            });
        }
    }

    /// What is known of the folder on screen. Until it was looked through,
    /// all of a game counts as the game.
    fn parts(&self, games: &[&InstalledGame]) -> Parts {
        let known = self.known.as_ref().filter(|k| k.0 == self.folder).map(|k| k.1);
        known.unwrap_or_else(|| Parts { games: games.iter().map(|g| g.size_on_disk).sum(), ..Default::default() })
    }

    /// The folder, the bar and its legend, and the menu of the folder.
    fn space(&mut self, ui: &mut Ui, ctx: &mut Ctx, drive: &Folder, games: &[&InstalledGame], dialog: &mut Option<StorageDialog>) {
        let parts = self.parts(games);
        let other = drive.total.saturating_sub(drive.free).saturating_sub(parts.total());
        let kinds = [
            (GAMES, t!("Games"), parts.games),
            (DLC, t!("DLC|storage"), parts.dlc),
            (WORKSHOP, t!("Workshop|storage"), parts.workshop),
            (UPDATES, t!("Updates|storage"), parts.updates),
            (SHADERS, t!("Shaders|storage"), parts.shaders),
            (OTHER, t!("Non-Steam|storage"), other),
        ];
        // The legend, in lines of 20 points as wide as the bar.
        let wide = ui.available_width() - 16.0 - 44.0;
        let (mut legend, mut at) = (Vec::new(), Vec2::ZERO);
        for (color, name, bytes) in kinds.into_iter().chain([(FREE, t!("Free|storage"), drive.free)]).filter(|k| k.2 > 0) {
            let text = caps(ui.painter(), 10.0, &[(name, Color32::WHITE), (&format!(" {}", ui::bytes_short(bytes, 2)), VALUE)], wide - 12.0);
            let width = 12.0 + text.size().x;
            if at.x + width > wide && at.x > 0.0 {
                at = vec2(0.0, at.y + 20.0);
            }
            legend.push((color, text, at));
            at.x += width + 10.0;
        }
        let (rect, ground) = ui.allocate_exact_size(vec2(ui.available_width(), 101.0 + at.y), Sense::hover());
        let inner = rect.shrink2(vec2(8.0, 0.0));
        let p = ui.painter();
        let shown = drive.path.display().to_string().to_uppercase();
        let path = s::cut_path(p, &shown, bold(12.0, s::TEXT_DEAD), inner.width());
        let whole = path.text() == shown;
        s::galley(p, pos2(inner.left(), rect.top() + 34.5), Align::Min, path, s::TEXT_DEAD);
        if !whole {
            ui.interact(inner.with_max_y(rect.top() + 46.0), ground.id.with("path"), Sense::hover()).on_hover_text(drive.path.display().to_string());
        }
        let bar = Rect::from_min_size(pos2(inner.left(), rect.top() + 50.0), vec2(wide, 8.0));
        paint_bar(ui.painter(), bar, kinds.map(|k| (k.0, k.2)), drive.total);
        for (color, text, at) in legend {
            let at = pos2(bar.left(), rect.top() + 74.0) + at;
            ui.painter().circle_filled(at + vec2(4.0, 0.0), 4.0, color);
            s::galley(ui.painter(), at + vec2(12.0, 0.0), Align::Min, text, color);
        }
        let spot = Rect::from_min_size(pos2(inner.right() - 28.0, rect.top() + 49.0), Vec2::splat(28.0));
        let more = ui.interact(spot, ground.id.with("more"), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
        more.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, t!("Folder options")));
        ui.painter().rect_filled(spot, 2.0, if more.hovered() { hex(0x464d58) } else { s::MENU });
        g::paint(ui, spot.shrink(6.0), g::DOTS, Color32::WHITE);
        s::focus(ui, &more, spot, 2.0);
        s::menu_under(&more, 4, |ui| {
            if !drive.usual && s::menu_item(ui, t!("Make Default")).clicked() {
                if let Err(e) = local::libraries::set_default_library(&drive.path) {
                    ctx.toast(e.to_string());
                }
                self.folders.forget();
                ui.close();
            }
            if s::menu_item(ui, t!("Browse Folder")).clicked() {
                local::open_folder(&drive.path);
                ui.close();
            }
            let mut open = |ui: &mut Ui, label: &str, what: &dyn Fn() -> LibraryDialog| {
                if s::menu_item(ui, label).clicked() {
                    *dialog = Some(StorageDialog::Library(what()));
                    ui.close();
                }
            };
            let egui = ui.ctx().clone();
            open(ui, t!("Repair Library"), &|| LibraryDialog::repair(&egui, drive.path.clone()));
            open(ui, t!("Rename Library"), &|| LibraryDialog::Rename { path: drive.path.clone(), name: local::libraries::label(&ctx.local.steam_root, &drive.path) });
            // The folder of Steam itself stays.
            if drive.path != ctx.local.steam_root {
                open(ui, t!("Remove Library"), &|| LibraryDialog::Remove { path: drive.path.clone(), name: drive.name.clone() });
            }
            if s::menu_item(ui, t!("Restore game backup…|steam")).clicked() {
                *dialog = Some(StorageDialog::Restore(RestoreDialog::new(ctx)));
                ui.close();
            }
        });
    }

    /// The drive on screen. A click opens the list of all.
    fn choice(&mut self, ui: &mut Ui, ctx: &mut Ctx, drives: &[Folder], at: usize) {
        let room = |d: &Folder| t!("{free} free of {total}", free = ui::bytes_short(d.free, 1), total = ui::bytes_short(d.total, 1));
        let drive = &drives[at];
        let (rect, field) = ui.allocate_exact_size(vec2(ui.available_width(), 39.0), Sense::click());
        let field = field.on_hover_cursor(egui::CursorIcon::PointingHand);
        field.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, &drive.name));
        let k = ui.ctx().animate_bool_with_time(field.id.with("over"), field.hovered(), 0.2);
        let y = rect.top() + 20.0;
        let p = ui.painter();
        p.rect_filled(rect, 2.0, w::mix(hex(0x292e36), s::MENU, k));
        g::paint(ui, Rect::from_min_size(pos2(rect.left() + 16.0, y - 10.0), Vec2::splat(20.0)), g::DRIVE, Color32::WHITE);
        let text = caps(p, 12.0, &[(&room(drive), Color32::WHITE)], rect.width() - 43.0 - 65.0 - 20.0);
        let end = s::galley(p, pos2(rect.right() - 43.0, y), Align::Max, text, Color32::WHITE).left();
        let format = egui::TextFormat::simple(w::font_medium(14.0), Color32::WHITE);
        let name = drive.shown(p, format, (end - rect.left() - 65.0 - if drive.usual { 20.0 } else { 0.0 }).max(20.0));
        let name = s::galley(p, pos2(rect.left() + 49.0, y), Align::Min, name, Color32::WHITE);
        p.hline(name.x_range(), y + 6.5, Stroke::new(1.0, Color32::WHITE));
        if drive.usual {
            let star = Rect::from_center_size(pos2(name.right() + 11.0, y - 1.0), Vec2::splat(14.0));
            g::paint(ui, star, g::STAR, YELLOW);
            ui.interact(star, field.id.with("usual"), Sense::hover()).on_hover_text(t!("New games go to this drive unless you choose another"));
        }
        s::arrow_down(p, pos2(rect.right() - 21.5, y), hex(0x189cff));
        s::focus(ui, &field, rect, 2.0);
        s::drop_list(&field, List::SETTINGS, |ui| {
            for (i, drive) in drives.iter().enumerate() {
                if s::drop_row(ui, List::SETTINGS, &format!("{}    {}", drive.name, room(drive)), i == at).clicked() {
                    self.folder = drive.path.clone();
                    self.ticked = None;
                    ui.close();
                }
            }
            if s::drop_row(ui, List::SETTINGS, t!("Add Drive"), false).clicked() {
                ui.close();
                add_library_folder(ctx);
            }
        });
    }

    /// The number of games and their order.
    fn heading(&mut self, ui: &mut Ui, count: usize) {
        let (rect, ground) = ui.allocate_exact_size(vec2(ui.available_width(), 29.0), Sense::hover());
        let inner = rect.shrink2(vec2(8.0, 0.0));
        let y = rect.top() + 15.0;
        let p = ui.painter();
        let name = s::line(p, pos2(inner.left(), y), Align::Min, t!("Items|storage"), w::font_medium(16.0), Color32::WHITE);
        let number = s::line(p, pos2(name.right() + 9.0, y), Align::Min, &count.to_string(), w::font_medium(16.0), s::TEXT_DIM);
        let orders = [(Order::Name, t!("Alphabetical|storage")), (Order::Played, t!("Last Played|sort")), (Order::Size, t!("Size on Disk|storage"))];
        let shown = orders.iter().find(|o| o.0 == self.order).map_or("", |o| o.1);
        for (i, width) in [14.0, 11.0, 8.0].into_iter().enumerate() {
            let line = Rect::from_min_size(pos2(inner.right() - 15.0, y - 6.0 + 5.0 * i as f32), vec2(width, 2.0));
            p.rect_filled(line, 0.0, Color32::WHITE);
        }
        let text = s::cut(p, shown, w::font(16.0), Color32::WHITE, inner.right() - 29.0 - number.right() - 40.0);
        let text = s::galley(p, pos2(inner.right() - 29.0, y), Align::Max, text, Color32::WHITE);
        let tip = pos2(text.left() - 16.0, y + 4.0);
        p.add(Shape::convex_polygon(vec![tip - vec2(7.0, 7.0), tip + vec2(7.0, -7.0), tip], Color32::WHITE, Stroke::NONE));
        p.hline(egui::Rangef::new(number.right() + 10.0, (tip.x - 18.0).max(number.right() + 10.0)), y, Stroke::new(2.0, hex(0x2f363f)));
        let spot = Rect::from_min_max(pos2(tip.x - 11.0, rect.top()), pos2(inner.right(), rect.bottom()));
        let field = ui.interact(spot, ground.id.with("order"), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
        field.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, shown));
        s::focus(ui, &field, spot, 2.0);
        s::drop_list(&field, List::SETTINGS, |ui| {
            for (order, name) in orders {
                if s::drop_row(ui, List::SETTINGS, name, order == self.order).clicked() {
                    self.order = order;
                    ui.close();
                }
            }
        });
    }

    /// A row, which is one large check box.
    fn game(&mut self, ui: &mut Ui, ctx: &Ctx, game: &InstalledGame) {
        let parts = self.known.as_ref().and_then(|k| k.2.get(&game.app_id)).copied().unwrap_or_default();
        // The shaders of a game are named from 1 MB on.
        let sizes = [(g::PUZZLE, t!("DLC|storage"), parts.dlc), (g::TOOLS, t!("Workshop|storage"), parts.workshop), (g::SPHERE, t!("Shaders|storage"), parts.shaders)];
        let mut lines: Vec<(g::Glyph, &str, String)> =
            sizes.into_iter().filter(|l| l.2 > if l.0 == g::SPHERE { 1 << 20 } else { 0 }).map(|(glyph, name, size)| (glyph, name, ui::bytes_short(size, 2))).collect();
        lines.extend(game.last_played.map(|played| (g::CLOCK, t!("Last Played|storage"), ui::date(played))));
        let high = 58.0 + 26.0 * lines.len().saturating_sub(1) as f32;
        let (row, resp) = ui.allocate_exact_size(vec2(ui.available_width(), high), Sense::click());
        let on = self.ticked == Some(game.app_id);
        if resp.clicked() {
            self.ticked = (!on).then_some(game.app_id);
        }
        if resp.gained_focus() {
            resp.scroll_to_me(None);
        }
        if !ui.is_rect_visible(row) {
            return;
        }
        resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, on, &game.name));
        let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
        let over = ui.ctx().animate_bool_with_time(resp.id.with("over"), resp.hovered(), 0.2);
        ui.painter().rect_filled(row, 0.0, Color32::from_rgba_unmultiplied(0x3d, 0x44, 0x50, (0x94 as f32 * over) as u8));
        let inner = row.shrink2(vec2(8.0, 0.0));
        let y = row.center().y;
        let picture = Rect::from_min_size(pos2(inner.left(), y - 22.5), vec2(98.0, 45.0));
        if !w::paint_cover(ui, picture, &model::art::header(game.app_id), egui::CornerRadius::ZERO) {
            ui.painter().rect_filled(picture, 0.0, s::MENU);
        }
        let spot = Rect::from_center_size(pos2(inner.right() - 17.0, y), Vec2::splat(18.0));
        let p = ui.painter();
        p.rect_filled(spot, 2.0, if resp.hovered() { s::TEXT_DEAD } else { s::MENU });
        let k = ui.ctx().animate_bool_with_time(resp.id.with("on"), on, 0.18);
        if k > 0.0 {
            s::check_mark(p, spot, k, resp.hovered(), true);
        }
        s::focus(ui, &resp, spot, 2.0);
        let size = match ctx.state.moving.get(&game.app_id) {
            Some(moving) => t!("Moving… {percent} %", percent = (moving.fraction() * 100.0) as u32),
            None => ui::bytes_short(game.size_on_disk, 2),
        };
        let size = caps(p, 12.0, &[(&size, Color32::WHITE)], inner.width() / 2.0);
        let end = s::galley(p, pos2(inner.right() - 42.0, y), Align::Max, size, Color32::WHITE).left();
        let left = picture.right() + 16.0;
        let name = |y: f32| {
            s::galley(p, pos2(left, y), Align::Min, short(p, &game.name, end - left - 12.0), Color32::WHITE);
        };
        // The name and lines of 22 points, in the middle of the row.
        name(y - 11.0 * lines.len() as f32);
        for (i, (glyph, label, value)) in lines.into_iter().enumerate() {
            let y = y + 10.0 + 22.0 * i as f32 - 11.0 * (high - 58.0) / 26.0;
            g::paint(ui, Rect::from_center_size(pos2(left + 8.0, y), Vec2::splat(14.7)), glyph, s::TEXT_DIM);
            let line = caps(p, 12.0, &[(label, s::TEXT_DIM), (&format!(" {value}"), s::TEXT_DEAD)], end - left - 20.0 - 12.0);
            s::galley(p, pos2(left + 20.0, y), Align::Min, line, s::TEXT_DIM);
        }
    }

    /// The two buttons at the bottom of the window, and what they are about.
    fn actions(&mut self, ui: &mut Ui, ctx: &mut Ctx, foot: Rect, drives: usize, tools: &[client::tools::Row], dialog: &mut Option<StorageDialog>) {
        let here = |g: &&InstalledGame| Some(g.app_id) == self.ticked && g.library == self.folder;
        let tool = tools.iter().find(|t| t.installed.as_ref().is_some_and(|g| here(&g)));
        let game = ctx.local.games.iter().find(here).or(tool.and_then(|t| t.installed.as_ref())).cloned();
        let busy = game.as_ref().is_some_and(|g| ctx.state.moving.contains_key(&g.app_id) || ctx.state.playing == Some(g.app_id));
        // One tool may run in another, which then has to go first.
        let needed_by = tool.and_then(|t| t.needed_by.as_ref());
        let row = foot.with_max_y(foot.top() + 34.0);
        let width = ((row.width() - 48.0) / 2.0).min(140.0);
        if let Some(game) = &game {
            let text = t!("Selected {n} app ({size})", n = 1, size = ui::bytes_short(game.size_on_disk, 1));
            let format = egui::TextFormat { extra_letter_spacing: 0.5, ..egui::TextFormat::simple(w::font(12.0), Color32::WHITE) };
            let text = s::cut_job(ui.painter(), egui::text::LayoutJob::single_section(text.to_uppercase(), format), row.width() - 2.0 * width - 64.0);
            s::galley(ui.painter(), pos2(row.left() + 16.0, row.center().y), Align::Min, text, Color32::WHITE);
        }
        // Lighter than the buttons of a card, once they can be used.
        let look = |ready: bool| if ready { Look::Grey } else { Look::Card };
        let stays = tool.is_some_and(|t| client::tools::stays_with_steam(t.app_id));
        let (removes, moves) = (game.is_some() && !busy && needed_by.is_none(), game.is_some() && !busy && drives > 1 && !stays);
        let mut side = ui.new_child(egui::UiBuilder::new().max_rect(row.shrink2(vec2(16.0, 0.0))).layout(Layout::right_to_left(Align::Min)));
        side.spacing_mut().item_spacing.x = 16.0;
        side.add_enabled_ui(moves, |ui| {
            let mut resp = s::button_sized(ui, t!("Move|steam"), look(moves), 34.0, 13.0, width);
            if stays {
                resp = resp.on_disabled_hover_text(t!("Steam keeps this in its own folder."));
            }
            if resp.clicked()
                && let Some(game) = game.clone()
            {
                let name = game.name.clone();
                *dialog = Some(StorageDialog::Move(crate::builtin::storage_ui::MoveDialog::new(game, name, ctx)));
            }
        });
        side.add_enabled_ui(removes, |ui| {
            let mut resp = s::button_sized(ui, t!("Uninstall"), look(removes), 34.0, 13.0, width);
            if let Some(name) = needed_by {
                resp = resp.on_disabled_hover_text(t!("Needed by {name}", name = name));
            }
            match &game {
                Some(tool) if resp.clicked() && local::is_tool(tool.app_id, &tool.name) => crate::builtin::tools::ask_removal(ui.ctx(), tool),
                Some(game) if resp.clicked() => ctx.navigate("library", Some(format!("uninstall:{}", game.app_id))),
                _ => {}
            }
        });
    }
}

/// A name in at most `width` points.
fn short(p: &egui::Painter, name: &str, width: f32) -> Arc<egui::Galley> {
    s::cut(p, name, w::font_medium(14.0), Color32::WHITE, width.max(20.0))
}

fn bold(size: f32, color: Color32) -> egui::TextFormat {
    egui::TextFormat { extra_letter_spacing: 0.5, ..egui::TextFormat::simple(w::font_bold(size), color) }
}

/// Bold capitals in at most `width` points.
fn caps(p: &egui::Painter, size: f32, parts: &[(&str, Color32)], width: f32) -> Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::default();
    for (text, color) in parts {
        job.append(&text.to_uppercase(), 0.0, bold(size, *color));
    }
    s::cut_job(p, job, width)
}

/// The `parts` of a drive of `total` bytes, each in its color, and free space with its stripes.
fn paint_bar(p: &egui::Painter, bar: Rect, parts: [(Color32, u64); 6], total: u64) {
    p.rect_filled(bar, 4.0, FREE);
    let used = share(parts.iter().map(|p| p.1).sum(), total, bar.width());
    let free = bar.with_min_x(bar.left() + used).with_max_x(bar.right() - 4.0);
    let clipped = p.with_clip_rect(p.clip_rect().intersect(free));
    let mut x = free.left() + 7.0;
    while x < free.right() {
        let (top, bottom) = (free.top(), free.bottom());
        let stripe = vec![pos2(x + 4.0, top), pos2(x + 18.0, top), pos2(x + 10.0, bottom), pos2(x - 4.0, bottom)];
        clipped.add(Shape::convex_polygon(stripe, hex(0x363d48), Stroke::NONE));
        x += 28.0;
    }
    let round = egui::CornerRadius { nw: 4, sw: 4, ne: 0, se: 0 };
    // The last one first: each ends where the next one begins.
    let mut to = parts.iter().map(|p| p.1).sum();
    for (color, bytes) in parts.into_iter().rev() {
        if bytes > 0 {
            p.rect_filled(bar.with_max_x(bar.left() + share(to, total, bar.width())), round, color);
        }
        to -= bytes;
    }
}

/// Pictures of the store and the library that Aurora keeps on the disk.
fn cache(ui: &mut Ui) {
    let id = Id::unique("image-cache-size");
    let size = ui.data(|d| d.get_temp::<u64>(id)).unwrap_or_else(|| {
        let size = crate::image_cache::size();
        ui.data_mut(|d| d.insert_temp(id, size));
        size
    });
    let help = t!("{size} of store and library pictures, kept so pages open instantly and work offline.", size = ui::bytes(size));
    if button(ui, t!("Picture cache"), &help, t!("Clear")) {
        crate::image_cache::clear(ui.ctx());
        ui.data_mut(|d| d.insert_temp(id, 0u64));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn games_come_in_the_order_that_was_chosen() {
        let game = |app_id, name: &str, size_on_disk, last_played| InstalledGame {
            app_id,
            name: name.into(),
            install_dir: PathBuf::new(),
            library: PathBuf::new(),
            size_on_disk,
            last_updated: None,
            last_update_bytes: None,
            last_played,
            playtime_minutes: None,
            state: model::InstallState::Installed,
        };
        let games = [game(1, "beta", 10, Some(5)), game(2, "Alpha", 30, None), game(3, "gamma", 20, Some(9))];
        let ids = |order| {
            let mut list: Vec<_> = games.iter().collect();
            sort(&mut list, order);
            list.iter().map(|g| g.app_id).collect::<Vec<_>>()
        };
        assert_eq!(ids(Order::Name), [2, 1, 3]);
        assert_eq!(ids(Order::Played), [3, 1, 2]);
        assert_eq!(ids(Order::Size), [2, 3, 1]);
    }

    /// Proton takes space like a game. It has its own question before it goes,
    /// and none at all while another tool runs in it.
    #[test]
    fn tools_are_in_the_list_with_the_games() {
        let top = std::env::temp_dir().join(format!("sir-storage-tools-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&top);
        std::fs::create_dir_all(top.join("steamapps/common/Proton")).unwrap();
        std::fs::write(top.join("steamapps/common/Proton/toolmanifest.vdf"), r#""manifest" { "require_tool_appid" "4183110" }"#).unwrap();
        std::fs::create_dir_all(top.join("other/steamapps")).unwrap();
        for (id, name, folder) in [(4628710, "Proton 11.0", "Proton"), (4183110, "Steam Linux Runtime 4.0", "Runtime"), (local::REDISTRIBUTABLES, "Steamworks Common Redistributables", "Shared"), (7, "Game", "Game")] {
            let text = format!(r#""AppState" {{ "appid" "{id}" "name" "{name}" "installdir" "{folder}" "StateFlags" "4" "SizeOnDisk" "{id}" }}"#);
            std::fs::write(top.join(format!("steamapps/appmanifest_{id}.acf")), text).unwrap();
        }
        let egui = egui::Context::default();
        ui::install_fonts(&egui);
        let theme = Theme { widget_style: ui::WidgetStyle::Steam, ..Theme::nevko() };
        theme.apply(&egui);
        let (state, client) = (client::State::default(), client::Client::from_sender(tokio::sync::mpsc::unbounded_channel().0));
        let local = local::LocalState { steam_root: top.clone(), games: local::scan_library(&top), libraries: vec![top.clone(), top.join("other")], ..Default::default() };
        let mut view = State::default();
        let mut dialog = None;
        let mut frame = |view: &mut State, events: Vec<egui::Event>| {
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(700.0, 800.0))), events, ..Default::default() };
            let (mut registry, mut actions) = (extensions::Registry::default(), Vec::new());
            let mut out = egui.run_ui(input, |ui| view.show(ui, &theme, &mut Ctx::new(&state, &local, &theme, 1.0, &client, &mut registry, &mut actions), &mut dialog));
            out.textures_delta.clear();
            crate::steam::settings_window::texts(&out.shapes)
        };
        // The tools are read on a thread.
        let mut texts = Vec::new();
        for _ in 0..200 {
            texts = frame(&mut view, vec![]);
            if texts.iter().any(|t| t.0 == "Proton 11.0") {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let at = |texts: &[(String, Rect)], text: &str| texts.iter().find(|t| t.0 == text).unwrap_or_else(|| panic!("no {text} in {:?}", texts.iter().map(|t| &t.0).collect::<Vec<_>>())).1.center();
        assert!(at(&texts, "Proton 11.0").y < at(&texts, "Steam Linux Runtime 4.0").y && at(&texts, "Steam Linux Runtime 4.0").y < at(&texts, "Game").y, "by size");
        // The redistributables have their place in Steam's folder.
        let moves = [("Move", local::REDISTRIBUTABLES, "Move Content", false), ("Move", 4628710, "Move Content", true)];
        let removals = [("Uninstall", 4183110, "Uninstall Proton 11.0?", false), ("Uninstall", 4628710, "Uninstall Proton 11.0?", true)];
        for (label, id, name, asks) in removals.into_iter().chain(moves) {
            view.ticked = Some(id);
            if label == "Move" {
                // The question before is answered.
                for pressed in [true, false] {
                    frame(&mut view, vec![egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed, repeat: false, modifiers: Default::default() }]);
                }
            }
            let button = at(&frame(&mut view, vec![]), label);
            let press = |pressed| egui::Event::PointerButton { pos: button, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
            for events in [vec![egui::Event::PointerMoved(button)], vec![press(true)], vec![press(false)]] {
                frame(&mut view, events);
            }
            assert_eq!(frame(&mut view, vec![]).iter().any(|t| t.0 == name), asks, "{label} {id}");
        }
        let _ = std::fs::remove_dir_all(&top);
    }

    #[test]
    fn a_look_that_takes_long_is_waited_for() {
        let egui = egui::Context::default();
        let mut view = State { folder: "/nonexistent".into(), ..Default::default() };
        // It was asked for some time ago and is still at work.
        let out = Usage::default();
        view.usage = Some((view.folder.clone(), None, out.clone()));
        view.look(&egui);
        assert!(view.known.is_none());
        *out.lock().unwrap() = Some((Parts { games: 5, ..Default::default() }, HashMap::new()));
        view.look(&egui);
        assert_eq!(view.known.as_ref().map(|k| k.1.games), Some(5));
        assert!(view.usage.as_ref().is_some_and(|u| u.1.is_some() && Arc::ptr_eq(&u.2, &out)), "the next one is a minute away");
        // Another folder doesn't wait for it, and never gets its numbers.
        view.folder = "/another".into();
        view.look(&egui);
        assert!(view.known.as_ref().is_some_and(|k| k.0 != view.folder));
        assert!(view.usage.as_ref().is_some_and(|u| u.0 == view.folder && u.1.is_none()));
    }

    #[test]
    fn a_bar_never_gets_longer_than_the_drive() {
        assert_eq!(share(25, 100, 200.0), 50.0);
        assert_eq!(share(300, 100, 200.0), 200.0);
        // A drive that cannot be read has no size.
        assert_eq!(share(0, 0, 200.0), 0.0);
    }
}
