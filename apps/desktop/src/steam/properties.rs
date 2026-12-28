//! The Properties window of a game. A child module of `builtin::library_props`.
//! The frame, the list and the cards are those of the settings window.
//!
//! Steam's entries come first on a page, in its order. What only Aurora has
//! stands after them.
//!
//! shortcut: one window, which goes over to the game that was asked for last.
//! Steam opens one for each game; that needs a list in place of `Library::props`.

use super::*;
use crate::builtin::storage_ui::{BackupDialog, Folders, MoveDialog, StorageDialog};
use crate::steam::glyphs;
use crate::steam::settings_window::{self as window, Entry};
use egui::{Color32, CornerRadius, Id, Pos2, Rect, Response, Role, Stroke, UiBuilder, Vec2, ViewportId, WidgetInfo, pos2};
use local::manage::WorkshopItem;
use std::collections::{HashMap, HashSet};
use ui::steam_style::{self as s, List, Look, hex};

#[path = "properties_workshop.rs"]
mod workshop;

/// Size of the window at first, and the smallest one.
const SIZE: [f32; 2] = [842.0, 601.0];
const SQUARE: CornerRadius = CornerRadius::ZERO;
/// Black line around a table.
const EDGE: Color32 = hex(0x0e141b);
/// Text in a table, and of the lines about the build.
const LABEL: Color32 = hex(0xdfe3e6);
const SOFT: Color32 = hex(0xb8bcbf);
/// A line of a table of DLC, with a picture of 90 x 42.
const DLC_ROW: f32 = 58.0;

/// What this window remembers between frames. It is a part of [`Props`], so it
/// is new for each game.
#[derive(Default)]
pub(in crate::builtin::library) struct State {
    /// The window has shown this game.
    seen: bool,
    /// When the pages were first drawn. It is in the id of all that is on them,
    /// so no field, scroll bar or Ctrl+Z goes on from the game before.
    since: Option<u64>,
    /// The keyboard was in a text field in the last frame. Escape leaves that first.
    typing: bool,
    folders: Folders,
    dlc_order: (Column, bool),
    /// The switches for each DLC on the page about privacy are unfolded.
    private_dlc: Option<bool>,
    /// The files were checked from this window.
    checked: bool,
    /// The files that leave the cloud when the question is answered, and what they are called in it.
    delete_saves: Option<(Vec<String>, String)>,
    workshop: workshop::State,
}

/// What the table of DLC is sorted by.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
enum Column {
    Install,
    Name,
    #[default]
    Added,
    Size,
}

/// The game that the window is about.
struct Game {
    id: AppId,
    name: String,
    installed: Option<InstalledGame>,
    owned: Option<OwnedApp>,
    /// Its place among the non-Steam games.
    custom: Option<usize>,
}

/// A line in the table of DLC.
struct Dlc {
    id: AppId,
    name: String,
    /// It has a page and pictures in the store.
    pictured: bool,
    on: bool,
    /// Ticking it downloads something.
    content: bool,
    added: u64,
    size: u64,
}

fn sort_dlc(list: &mut [Dlc], (by, up): (Column, bool)) {
    list.sort_by(|a, b| {
        let names = model::cmp_ignore_case(&a.name, &b.name);
        let order = match by {
            Column::Name => names,
            // The first click puts what is installed and what is large at the top.
            Column::Install => b.on.cmp(&a.on),
            Column::Size => b.size.cmp(&a.size),
            Column::Added => a.added.cmp(&b.added),
        };
        if up { order } else { order.reverse() }.then(names)
    });
}

/// A rule in a list whose rows have two lines.
struct Rule {
    value: u8,
    /// The words before the rule itself, in a softer grey.
    lead: String,
    title: &'static str,
    about: &'static str,
}

fn window_id() -> ViewportId {
    ViewportId::from_hash_of("properties-window")
}

/// Whether the windows are those of Wayland, where a program cannot raise them.
fn wayland() -> bool {
    cfg!(target_os = "linux") && std::env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty())
}

/// The fill of a list or a field on a card.
fn sunken() -> Color32 {
    Color32::from_rgba_unmultiplied(0x3b, 0x3f, 0x48, 0x80)
}

/// A line over a part of the page that stands on its own, with the space around it.
fn rule(ui: &mut Ui, above: f32) {
    ui.add_space(above);
    let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
    ui.painter().rect_filled(line, SQUARE, sunken());
    ui.add_space(20.0);
}

/// Text under a [`s::group_title`] with `after` points under it.
fn intro(ui: &mut Ui, text: &str, after: f32) {
    ui.add_space(5.0);
    s::text(ui, text, 13.0, 19.0, s::TEXT_DIM);
    ui.add_space(after);
}

/// An underlined line of text that can be clicked.
fn link(ui: &mut Ui, text: &str, height: f32) -> Response {
    let font = w::font(14.0);
    let width = ui.painter().layout_no_wrap(text.to_owned(), font.clone(), s::TEXT_DIM).size().x;
    let (rect, resp) = ui.allocate_exact_size(vec2(width, height), Sense::click());
    resp.widget_info(|| WidgetInfo::labeled(Role::Link, ui.is_enabled(), text));
    let color = if resp.hovered() { LABEL } else { s::TEXT_DIM };
    s::line(ui.painter(), rect.left_center(), Align::Min, text, font, color);
    // The line of egui is 3 points lower than Steam's.
    let y = rect.center().y.round() + 6.0;
    ui.painter().rect_filled(Rect::from_x_y_ranges(rect.x_range(), y..=y + 1.0), SQUARE, color);
    s::focus(ui, &resp, rect.expand2(vec2(2.0, 0.0)), 2.0);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// A drop list as large as `rect`, whose rows and choice may have a second
/// line. Returns the rule that was picked.
fn rules(ui: &mut Ui, rect: Rect, now: u8, list: &[Rule]) -> Option<u8> {
    let resp = ui.allocate_rect(rect, Sense::click());
    let shown = list.iter().find(|r| r.value == now).unwrap_or(&list[0]);
    let name = format!("{}{}", shown.lead, shown.title);
    resp.widget_info(|| WidgetInfo::labeled(Role::ComboBox, true, &name));
    let k = ui.ctx().animate_bool_with_time(resp.id.with("over"), resp.hovered(), 0.2);
    ui.painter().rect_filled(rect, 2.0, w::mix(sunken(), hex(0x464d58), k));
    s::arrow_down(ui.painter(), pos2(rect.right() - 22.0, rect.center().y + 1.5), hex(0x189cff));
    two_lines(ui, rect.shrink2(vec2(14.0, 0.0)).with_max_x(rect.right() - 32.0), shown, if k > 0.5 { Color32::WHITE } else { s::TEXT });
    s::focus(ui, &resp, rect, 2.0);
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    let mut picked = None;
    s::drop_list(&resp, List::SETTINGS, |ui| {
        for (i, rule) in list.iter().enumerate() {
            if i == 1 {
                let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
                ui.painter().rect_filled(line, SQUARE, hex(0x67707b));
            }
            let wide = rule_width(ui, rule) + 2.0 * List::SETTINGS.indent;
            let size = vec2(if ui.is_sizing_pass() { wide } else { ui.available_width().max(wide) }, if rule.about.is_empty() { 40.0 } else { 56.0 });
            let (row, resp) = ui.allocate_exact_size(size, Sense::click());
            let current = rule.value == now;
            resp.widget_info(|| WidgetInfo::selected(Role::MenuItem, true, current, format!("{}{}", rule.lead, rule.title)));
            let over = resp.hovered() || resp.has_focus();
            if over || current {
                ui.painter().rect_filled(row, 2.0, if over { hex(0x464d58) } else { hex(0x3e444d) });
            }
            two_lines(ui, row.shrink2(vec2(List::SETTINGS.indent, 0.0)), rule, if over { Color32::WHITE } else { s::TEXT });
            if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                picked = Some(rule.value);
                ui.close();
            }
        }
    });
    picked.filter(|v| *v != now)
}

fn rule_line(rule: &Rule, color: Color32) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::single_section(rule.lead.clone(), egui::TextFormat::simple(w::font(13.0), SOFT));
    job.append(rule.title, 0.0, egui::TextFormat::simple(w::font(13.0), color));
    job
}

/// How wide the text of a rule is.
fn rule_width(ui: &Ui, rule: &Rule) -> f32 {
    let title = ui.painter().layout_job(rule_line(rule, s::TEXT)).size().x;
    title.max(ui.painter().layout_no_wrap(rule.about.to_owned(), w::font(12.0), s::TEXT_DIM).size().x).ceil()
}

fn two_lines(ui: &Ui, rect: Rect, rule: &Rule, color: Color32) {
    let p = ui.painter();
    let y = rect.center().y;
    let title = s::cut_job(p, rule_line(rule, color), rect.width());
    s::galley(p, pos2(rect.left(), if rule.about.is_empty() { y } else { y - 7.5 }), Align::Min, title, color);
    let about = s::cut(p, rule.about, w::font(12.0), s::TEXT_DIM, rect.width());
    s::galley(p, pos2(rect.left(), y + 8.5), Align::Min, about, s::TEXT_DIM);
}

/// A card about the files of a game: a sentence, a link under it and a button.
/// True when that was clicked.
fn file_card(ui: &mut Ui, label: &str, faq: Option<&str>, button: &str, enabled: bool) -> bool {
    s::card(ui, |ui| {
        let row = ui.available_rect_before_wrap();
        let mut side = ui.new_child(UiBuilder::new().max_rect(row).layout(Layout::right_to_left(Align::Min)));
        let clicked = side.add_enabled_ui(enabled, |ui| s::card_button(ui, button)).inner.clicked();
        let used = side.min_rect();
        let mut text = ui.new_child(UiBuilder::new().id_salt("text").max_rect(row.with_max_x(used.left() - 12.0)));
        text.spacing_mut().item_spacing.y = 0.0;
        // Two lines are a little lower than the button.
        text.add_space(if faq.is_some() { 0.0 } else { 1.0 });
        s::text(&mut text, label, 14.0, 18.0, if enabled { s::TEXT } else { s::TEXT_DEAD });
        if let Some(page) = faq
            && link(&mut text, t!("Read the FAQ"), 18.0).clicked()
        {
            crate::links::open_http(&format!("https://help.steampowered.com/faqs/view/{page}"));
        }
        ui.allocate_space(vec2(row.width(), text.min_rect().height().max(used.height())));
        clicked
    })
}

/// The words for the files of a game, which depend on what it is: a sentence
/// and a button for a backup, for another folder and for a check.
fn file_words(kind: &str) -> [&'static str; 5] {
    match kind {
        "application" | "config" => [
            t!("Save a copy of this application's installed files to restore it from later"),
            t!("Backup software files"),
            t!("Choose another folder or drive for this application's files"),
            t!("Find and replace this application's damaged or missing files"),
            t!("Verify integrity of software files"),
        ],
        "tool" => [
            t!("Save a copy of this tool's installed files to restore it from later"),
            t!("Backup tool files"),
            t!("Choose another folder or drive for this tool's files"),
            t!("Find and replace this tool's damaged or missing files"),
            t!("Verify integrity of tool files"),
        ],
        "demo" => [
            t!("Save a copy of this demo's installed files to restore it from later"),
            t!("Backup demo files"),
            t!("Choose another folder or drive for this demo's files"),
            t!("Find and replace this demo's damaged or missing files"),
            t!("Verify integrity of demo files"),
        ],
        "music" => [
            t!("Save a copy of this soundtrack's installed files to restore it from later"),
            t!("Backup soundtrack files"),
            t!("Choose another folder or drive for this soundtrack's files"),
            t!("Find and replace this soundtrack's damaged or missing files"),
            t!("Verify integrity of soundtrack files"),
        ],
        "video" | "series" | "episode" => [
            t!("Save a copy of this video's installed files to restore it from later"),
            t!("Backup video files"),
            t!("Choose another folder or drive for this video's files"),
            t!("Find and replace this video's damaged or missing files"),
            t!("Verify integrity of video files"),
        ],
        _ => [
            t!("Save a copy of this game's installed files to restore it from later"),
            t!("Backup game files"),
            t!("Choose another folder or drive for this game's files"),
            t!("Find and replace this game's damaged or missing files"),
            t!("Verify integrity of game files|steam"),
        ],
    }
}

/// The versions that can be chosen. Those that need a code are left out:
/// Aurora cannot unlock them.
fn versions<'a>(owned: Option<&'a OwnedApp>, chosen: &str) -> Vec<&'a model::Branch> {
    owned.map(|o| o.branches.iter().filter(|b| !b.password || b.name == chosen).collect()).unwrap_or_default()
}

/// Whether a part of the game is installed, or on its way.
fn on_the_disk(ctx: &Ctx, game: &Game) -> bool {
    game.installed.is_some() || matches!(super::super::setup_state(ctx, game.id, false), super::super::Setup::Downloading(_))
}

/// The DLC of a game that the account owns.
fn dlc_of<'a>(ctx: &Ctx<'a>, game: AppId) -> impl Iterator<Item = &'a OwnedApp> {
    ctx.state.apps.iter().flat_map(|apps| apps.values()).filter(move |a| a.is_dlc() && a.parent == Some(game))
}

/// The picture of a DLC with the corner that marks it, or the one of its game.
fn dlc_picture(ui: &Ui, rect: Rect, id: AppId, game: AppId, pictured: bool) {
    let own = art::header(id);
    let of_game = art::header(game);
    let urls: &[&str] = if pictured { &[&own, &of_game] } else { &[&of_game] };
    if !w::paint_cover_first(ui, rect, urls, SQUARE) {
        ui.painter().rect_filled(rect, SQUARE, s::MENU);
    }
    let corner = [rect.min, rect.min + vec2(24.0, 0.0), rect.min + vec2(0.0, 24.0)];
    ui.painter().add(egui::Shape::convex_polygon(corner.to_vec(), hex(0xa94fb0), Stroke::NONE));
}

/// A control at a place of its own. What follows does not move for it, as it
/// would with `Ui::put`.
fn at<R>(ui: &mut Ui, id: &str, rect: Rect, add: impl FnOnce(&mut Ui) -> R) -> R {
    add(&mut ui.new_child(UiBuilder::new().id_salt(id).max_rect(rect)))
}

/// The check box of a row.
fn tick(ui: &Ui, id: u64, center: Pos2, on: bool, name: &str, enabled: bool) -> Response {
    let spot = Rect::from_center_size(center, Vec2::splat(22.0));
    let resp = ui.interact(spot, ui.scope_id().with(("tick", id)), if enabled { Sense::click() } else { Sense::hover() });
    resp.widget_info(|| WidgetInfo::selected(Role::CheckBox, enabled, on, name));
    let k = ui.ctx().animate_bool_with_time(resp.id.with("on"), on, 0.18);
    s::check_mark(ui.painter(), spot, k, resp.hovered(), enabled);
    s::focus(ui, &resp, spot, 2.0);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// A title in the first row of a table. `up`: the table is sorted by it.
fn column(ui: &mut Ui, rect: Rect, label: &str, up: Option<bool>) -> bool {
    let resp = ui.interact(rect, ui.scope_id().with(("column", label)), Sense::click());
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, label));
    let color = if resp.hovered() { SOFT } else { s::TEXT_DIM };
    if resp.hovered() {
        ui.painter().rect_filled(rect, SQUARE, hex(0x464d58));
    }
    let text = s::line(ui.painter(), pos2(rect.left() + 8.0, rect.center().y), Align::Min, &label.to_uppercase(), w::font_medium(13.0), color);
    if let Some(up) = up {
        let c = pos2(text.right() + 8.0, rect.center().y);
        let y = if up { 2.5 } else { -2.5 };
        ui.painter().add(egui::Shape::convex_polygon(vec![c + vec2(-4.0, -y), c + vec2(4.0, -y), c + vec2(0.0, y)], hex(0x969696), Stroke::NONE));
    }
    s::focus(ui, &resp, rect.shrink(2.0), 2.0);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

impl Library {
    /// In place of `Library::properties_window`. Called whatever page the main
    /// window shows.
    pub(crate) fn steam_properties(&mut self, ui: &Ui, t: &Theme, ctx: &mut Ctx) -> bool {
        let egui = ui.ctx().clone();
        let Some(props) = &mut self.props else {
            if self.steam.properties.take().is_some() {
                window::closed(&egui, window_id());
            }
            return true;
        };
        let app = props.app;
        let asked = !std::mem::replace(&mut props.steam.seen, true);
        let shown = self.steam.properties.replace(app).filter(|_| asked);
        let custom = self.custom_index(app);
        let installed = ctx.local.games.iter().find(|g| g.app_id == app).cloned();
        let owned = ctx.state.apps.as_ref().and_then(|a| a.get(&app)).cloned();
        let name = custom.map(|i| self.custom[i].name.clone()).or_else(|| ctx.state.app_name(app).map(String::from)).or_else(|| installed.as_ref().map(|g| g.name.clone())).unwrap_or_default();
        let game = Game { id: app, name, installed, owned, custom };
        // The window is open already. It comes to the front, or a new one opens for the other game.
        match shown {
            Some(id) if id == app => {
                if window::raise(&egui, wayland(), window_id(), &game.name) {
                    return true;
                }
            }
            Some(_) => {
                window::closed(&egui, window_id());
                egui.request_repaint();
                return true;
            }
            None => {}
        }
        let mut leave = false;
        let open = window::window(&egui, window_id(), &game.name, SIZE, |ui| leave |= self.steam_property_pages(ui, t, ctx, &game));
        if leave || !open {
            self.props = None;
        }
        true
    }

    /// Opens something in the main window, which has to come to the front, or in the settings.
    fn steam_go(&mut self, ctx: &mut Ctx, page: &str, arg: String) {
        ctx.navigate(page, Some(arg));
        self.steam.to_main |= page != "settings";
    }

    /// The pages of a game in the order of Steam's list.
    fn steam_page_names(&self, ctx: &Ctx, game: &Game) -> Vec<(PropTab, &'static str)> {
        let mut pages = Vec::new();
        if let Some(i) = game.custom {
            pages.push((PropTab::General, t!("Shortcut")));
            #[cfg(not(windows))]
            if client::non_steam_uses_proton(&self.custom[i].exe) {
                pages.push((PropTab::Compatibility, t!("Compatibility")));
            }
            #[cfg(windows)]
            let _ = i;
            pages.push((PropTab::Customization, t!("Customization")));
            return pages;
        }
        pages.push((PropTab::General, t!("General")));
        #[cfg(not(windows))]
        pages.push((PropTab::Compatibility, t!("Compatibility")));
        pages.push((PropTab::Updates, t!("Updates")));
        if on_the_disk(ctx, game) {
            pages.push((PropTab::Files, t!("Installed Files")));
        }
        if !versions(game.owned.as_ref(), "").is_empty() {
            pages.push((PropTab::Betas, t!("Game Versions & Betas")));
        }
        pages.push((PropTab::Controller, t!("Controller|steam")));
        if dlc_of(ctx, game.id).next().is_some() {
            pages.push((PropTab::Dlc, t!("DLC|steam")));
        }
        // 30: the category of games with a workshop.
        if game.owned.as_ref().is_some_and(|o| o.categories.contains(&30)) || game.installed.as_ref().is_some_and(|g| !local::manage::workshop_items(g).is_empty()) {
            pages.push((PropTab::Workshop, t!("Workshop|steam")));
        }
        pages.push((PropTab::Recording, t!("Game Recording")));
        pages.push((PropTab::Privacy, t!("Privacy")));
        pages.push((PropTab::Customization, t!("Customization")));
        pages
    }

    /// The list and the page beside it. True when Escape closes the window.
    fn steam_property_pages(&mut self, ui: &mut Ui, t: &Theme, ctx: &mut Ctx, game: &Game) -> bool {
        let pages = self.steam_page_names(ctx, game);
        let Some(props) = &mut self.props else { return true };
        let since = *props.steam.since.get_or_insert_with(|| ui.input(|i| i.time).to_bits());
        let ui = &mut ui.new_child(UiBuilder::new().id_salt(since).max_rect(ui.max_rect()));
        let asking = props.storage_dialog.is_some() || props.steam.delete_saves.is_some() || props.steam.workshop.busy();
        let leave = !asking && !props.steam.typing && !egui::Popup::is_any_open(ui.ctx()) && ui.input(|i| i.key_pressed(egui::Key::Escape));

        // A page that was asked for may not be there: a game without DLC, for example.
        let (mut tab, mut title) = pages.iter().copied().find(|p| p.0 == props.tab).unwrap_or(pages[0]);
        let list: Vec<Entry<PropTab>> = pages.iter().map(|&(tab, name)| Entry::Page(tab, name, None)).collect();
        if let Some(picked) = window::list(ui, &game.name, &list, tab) {
            props.tab = picked;
            (tab, title) = pages.iter().copied().find(|p| p.0 == picked).unwrap_or(pages[0]);
        }
        match tab {
            PropTab::Dlc => window::fixed_page(ui, title, |ui| self.steam_dlc_table(ui, ctx, game)),
            PropTab::Workshop => window::fixed_page(ui, title, |ui| self.steam_subscriptions(ui, ctx, game)),
            _ => {
                window::plain_page(ui, title, |ui| match tab {
                    PropTab::General if let Some(i) = game.custom => self.steam_shortcut(ui, ctx, i),
                    PropTab::General => self.steam_general(ui, ctx, game),
                    #[cfg(not(windows))]
                    PropTab::Compatibility => compatibility(ui, game),
                    PropTab::Updates => self.steam_rules(ui, ctx, game),
                    PropTab::Files => self.steam_files(ui, ctx, game),
                    PropTab::Betas => self.steam_versions(ui, ctx, game),
                    PropTab::Recording => self.steam_recording(ui, ctx, game),
                    PropTab::Controller => self.steam_input(ui, game),
                    PropTab::Privacy => self.steam_privacy(ui, ctx, game),
                    PropTab::Customization => self.steam_customization(ui, ctx, game),
                    PropTab::Dlc | PropTab::Workshop => {}
                });
            }
        }

        if ctx.state.moving.contains_key(&game.id) || ctx.state.backing_up.contains_key(&game.id) || ctx.state.restoring.is_some() {
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
        }
        if let Some(mut dialog) = self.props.as_mut().and_then(|p| p.storage_dialog.take())
            && dialog.show(ui, t, ctx, "props")
            && let Some(p) = &mut self.props
        {
            p.storage_dialog = Some(dialog);
        }
        self.steam_delete_saves(ui, ctx, game);
        if let Some(p) = &mut self.props {
            p.steam.typing = ui.ctx().text_edit_focused();
        }
        leave
    }

    /// What is chosen for the game, without a place in the saved list yet.
    fn steam_choices(&self, app: AppId) -> GameSettings {
        self.games.get(&app).cloned().unwrap_or_default()
    }

    /// Something that must not be disturbed uses the files of the game.
    fn steam_held(&self, ctx: &Ctx, app: AppId) -> bool {
        ctx.state.playing == Some(app) || self.uninstalling.contains_key(&app) || ctx.state.moving.contains_key(&app) || ctx.state.backing_up.contains_key(&app)
    }

    /// Fetches or removes what a choice changes. Steam does that at once. A
    /// game that is not installed only remembers the choice.
    /// `before`: the choices as they were, in case the player says no to it.
    fn steam_apply(&mut self, ctx: &mut Ctx, game: &Game, before: GameSettings) {
        if let Some(g) = &game.installed {
            self.apply_game_changes(ctx, game.id, g.library.clone());
            self.private_before(game.id, before);
        }
    }

    // ---------- general ----------

    fn steam_general(&mut self, ui: &mut Ui, ctx: &mut Ctx, game: &Game) {
        let app = game.id;
        let mut now = self.steam_choices(app);
        let flags = self.flags.as_ref().map(|f| *f.lock().unwrap()).unwrap_or_default();
        ui.add_enabled_ui(flags.overlay_enabled, |ui| {
            let mut on = now.overlay_on && flags.overlay_enabled;
            if s::setting_switch(ui, t!("Use the Aurora Overlay in games"), "", &mut on) {
                self.set_game_overlay(app, on);
            }
        });
        self.steam_language(ui, ctx, game, &now);

        if let Some(cloud) = game.owned.as_ref().and_then(|o| o.cloud.as_ref()) {
            s::group_title(ui, t!("Steam Cloud"));
            intro(ui, t!("Steam Cloud keeps this product's data, so you find it the same on all your computers."), 5.0);
            if flags.cloud {
                self.look_at_cloud(ctx, app, game.installed.as_ref());
                let mut on = !now.cloud_off;
                if s::setting_switch(ui, &t!("Store your {game} saves in Steam Cloud", game = game.name), "", &mut on) {
                    self.set_game_cloud(ctx, app, on);
                }
                self.steam_usage(ui, ctx, game, cloud.quota);
            } else if s::setting(ui, t!("Your Aurora settings turn Steam Cloud off for every game."), "", |ui| s::card_button(ui, t!("Manage Cloud Settings")).clicked()) {
                self.steam_go(ctx, "settings", "cloud".into());
            }
        }

        s::group_title(ui, t!("Launch Options"));
        self.steam_launch_entry(ui, game, &now);
        intro(ui, t!("If you know your way around, you can edit the launch options here."), 6.0);
        if s::input(ui, &mut now.args, "", ui.available_width(), false).changed() {
            self.settings_mut(app).args = now.args.clone();
        }

        rule(ui, 44.0);
        self.steam_shared(ui, ctx, app);
        self.steam_more(ui, ctx, game, &now);
    }

    /// The languages that the game has files for.
    fn steam_language(&mut self, ui: &mut Ui, ctx: &mut Ctx, game: &Game, now: &GameSettings) {
        let Some(owned) = &game.owned else { return };
        let mut codes: Vec<&str> = owned.depots.iter().map(|d| d.language.as_str()).filter(|l| !l.is_empty()).collect();
        // The files of English are often those that all languages share.
        if owned.languages.iter().any(|l| l == "english") && owned.depots.iter().any(|d| d.language.is_empty()) {
            codes.push("english");
        }
        codes.sort_unstable();
        codes.dedup();
        if codes.len() < 2 {
            return;
        }
        let names = super::super::steam::languages();
        let mut options = vec![("", t!("Same as Aurora"))];
        options.extend(codes.into_iter().map(|code| (code, names.iter().find(|n| n.0 == code).map_or(code, |n| n.1))));
        let mut pick = now.language.as_str();
        let help = t!("{game} runs in the language chosen here", game = game.name);
        let held = self.steam_held(ctx, game.id);
        if ui.add_enabled_ui(!held, |ui| s::setting(ui, t!("Language"), &help, |ui| s::choose(ui, &mut pick, &options))).inner {
            let before = self.steam_choices(game.id);
            self.settings_mut(game.id).language = pick.to_owned();
            self.steam_apply(ctx, game, before);
        }
    }

    /// What the saves take, at the right under their switch, and the question
    /// about saves that differ or a word about those that found no room.
    fn steam_usage(&mut self, ui: &mut Ui, ctx: &mut Ctx, game: &Game, quota: u64) {
        let report = ctx.state.cloud.get(&game.id);
        let used = report.map(|r| r.cloud_bytes);
        let quota = report.map(|r| r.quota_bytes).filter(|q| *q > 0).unwrap_or(quota);
        let size = |bytes| ui::bytes_short(bytes, 2);
        let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 20.0), Sense::hover());
        // The space between two cards is one point more than Steam has here.
        let y = row.center().y - 1.0;
        let left = t!("{size} available", size = size(quota.saturating_sub(used.unwrap_or(0))));
        let end = s::line(ui.painter(), pos2(row.right(), y), Align::Max, &left, w::font_medium(14.0), s::BLUE).left();
        let stored = t!("{size} stored", size = used.map_or("…".into(), size));
        s::line(ui.painter(), pos2(end, y), Align::Max, &format!("{stored} / "), w::font(14.0), s::TEXT_DIM);
        ui.add_space(5.0);
        if let Some(full) = report.filter(|r| r.conflicts.is_empty()).and_then(super::super::cloud::full) {
            ui.add_space(6.0);
            s::card(ui, |ui| s::text(ui, &full, 14.0, 18.0, hex(0xffc82c)));
        }
        let (Some(r), Some(g)) = (report.filter(|r| !r.conflicts.is_empty()), &game.installed) else { return };
        ui.add_space(6.0);
        let mut keep = None;
        s::card(ui, |ui| {
            s::text(ui, &cloud_words(r), 14.0, 18.0, hex(0xffc82c));
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(8.0, 0.0);
                if s::card_button(ui, t!("Use the cloud's saves")).clicked() {
                    keep = Some(client::cloud::Keep::Cloud);
                }
                if s::card_button(ui, t!("Keep this PC's saves")).clicked() {
                    keep = Some(client::cloud::Keep::Here(r.change));
                }
            });
        });
        if keep.is_some() {
            ctx.send(Command::CloudSync { app_id: game.id, install_dir: g.install_dir.clone(), mode: client::cloud::Mode::Sync, keep, then_launch: None });
        }
    }

    /// Which of its programs a game starts, when it has several.
    fn steam_launch_entry(&mut self, ui: &mut Ui, game: &Game, now: &GameSettings) {
        let entries = game.owned.as_ref().zip(game.installed.as_ref()).map(|(o, g)| client::launch_entries(o, &g.install_dir)).unwrap_or_default();
        if entries.len() < 2 {
            return;
        }
        let program = game.owned.as_ref().is_some_and(|o| o.kind == "application");
        let named: Vec<(String, String)> = entries.iter().enumerate().map(|(i, o)| (client::launch_entry_key(o), crate::steam::launch_choice::label(o, i, &game.name, program))).collect();
        let mut options = vec![("", t!("Ask when starting game"))];
        options.extend(named.iter().map(|(key, name)| (key.as_str(), name.as_str())));
        let mut pick = now.launch_entry.as_str();
        if s::setting(ui, t!("Selected Launch Option"), "", |ui| s::choose(ui, &mut pick, &options)) {
            self.settings_mut(game.id).launch_entry = pick.to_owned();
            client::set_app_launch_entry(game.id, pick);
        }
    }

    /// Whose copy of a game is used, when the Steam family has one.
    fn steam_shared(&mut self, ui: &mut Ui, ctx: &mut Ctx, app: AppId) {
        let Some(family) = ctx.state.family.as_ref().and_then(|s| s.as_ref().ok()).and_then(|s| s.family.as_ref()).filter(|f| f.shared_available) else { return };
        let me = ctx.state.steam_id;
        let (copy, copies) = (family.active_copy(app), family.copies(app, me).len());
        let text = match copy {
            _ if copies == 0 => return,
            Some(owner) if owner == me && copies == 1 => return,
            Some(owner) if owner == me => t!("Your Steam Family has other versions.").to_owned(),
            Some(owner) if copies > 1 => t!("{name}, from your Steam Family, shares this with you.", name = ctx.state.persona(owner).display_name()),
            _ => t!("Your Steam Family lends you this copy.").to_owned(),
        };
        s::text(ui, &text, 14.0, 20.0, s::TEXT_DIM);
        if copies > 1 && link(ui, t!("Change preferred copy|steam"), 20.0).clicked() {
            self.steam_go(ctx, "library", format!("copy:{app}"));
        }
    }

    /// What Aurora has beside Steam's entries.
    fn steam_more(&mut self, ui: &mut Ui, ctx: &mut Ctx, game: &Game, now: &GameSettings) {
        let app = game.id;
        s::group_title(ui, t!("More|steam"));
        let mut route = now.launch_route;
        let routes = [
            (client::LaunchRoute::Auto, t!("Auto")),
            (client::LaunchRoute::OfficialSteam, t!("Official Steam client")),
            (client::LaunchRoute::WindowlessHost, t!("Windowless Steam host")),
        ];
        let help = t!("Choose whether this game starts through the windowless Steam host or the official Steam client. Auto uses the official client when the game has anti-cheat.");
        if s::setting(ui, t!("Launch route"), help, |ui| s::choose(ui, &mut route, &routes)) {
            self.set_game_launch_route(app, route);
        }
        if let Some(theirs) = ctx.local.steam_launch_options.get(&app).filter(|o| o.trim() != now.args.trim())
            && s::setting(ui, t!("Launch options in the official client"), theirs, |ui| s::card_button(ui, t!("Import from Steam")).clicked())
        {
            self.settings_mut(app).args = theirs.clone();
        }
        if game.owned.as_ref().is_none_or(|o| o.cloud.is_none()) {
            return;
        }
        let report = ctx.state.cloud.get(&app);
        let syncing = ctx.state.cloud_syncing.contains(&app);
        if let Some(g) = &game.installed {
            let label = if syncing { t!("Syncing…") } else { t!("Sync now") };
            // A full cloud has a card under the switch.
            let words = report.map(cloud_words).filter(|words| report.and_then(super::super::cloud::full).as_ref() != Some(words)).unwrap_or_default();
            let clicked = s::setting(ui, t!("Cloud saves"), &words, |ui| ui.add_enabled_ui(!syncing, |ui| s::card_button(ui, label)).inner.clicked());
            if clicked {
                ctx.send(Command::CloudSync { app_id: app, install_dir: g.install_dir.clone(), mode: client::cloud::Mode::Sync, keep: None, then_launch: None });
            }
        }
        let backups = client::cloud::backups_dir(app);
        if backups.exists() && s::setting(ui, t!("Backups of replaced saves"), "", |ui| s::card_button(ui, t!("Browse…|steam")).clicked()) {
            local::open_folder(&backups);
        }
        if let Some(r) = report.filter(|r| !r.files.is_empty() && game.installed.is_some()) {
            self.steam_saves(ui, app, r, syncing);
        }
    }

    /// The files of the game in Steam Cloud, each with a cross that deletes it.
    fn steam_saves(&mut self, ui: &mut Ui, app: AppId, r: &model::CloudReport, syncing: bool) {
        let open = self.cloud_files_open.contains(&app);
        let mut delete = None;
        s::setting(ui, &t!("Files in the cloud ({n})", n = r.files.len()), "", |ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            if s::card_button(ui, if open { t!("Hide|steam") } else { t!("Show") }).clicked() && !self.cloud_files_open.remove(&app) {
                self.cloud_files_open.insert(app);
            }
            if open && ui.add_enabled_ui(!syncing, |ui| s::card_button(ui, t!("Delete all"))).inner.clicked() {
                delete = Some((r.files.iter().map(|f| f.raw.clone()).collect(), t!("all {n} files", n = r.files.len()).to_string()));
            }
        });
        if open {
            s::card(ui, |ui| {
                for f in &r.files {
                    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::hover());
                    let spot = Rect::from_center_size(pos2(row.right() - 9.0, row.center().y), Vec2::splat(18.0));
                    let cross = ui.interact(spot, ui.scope_id().with(&f.raw), if syncing { Sense::hover() } else { Sense::click() });
                    cross.widget_info(|| WidgetInfo::labeled(Role::Button, !syncing, t!("Delete from Steam Cloud")));
                    glyphs::paint(ui, spot.shrink(4.0), glyphs::CLOSE, if cross.hovered() { Color32::WHITE } else { s::TEXT_DIM });
                    s::focus(ui, &cross, spot, 2.0);
                    if cross.on_hover_text(t!("Delete from Steam Cloud")).clicked() {
                        delete = Some((vec![f.raw.clone()], f.name.clone()));
                    }
                    let when = if f.time > 0 { format!("{}   {}", ui::bytes_short(f.size, 2), ui::ago(f.time)) } else { ui::bytes_short(f.size, 2) };
                    let end = s::line(ui.painter(), pos2(spot.left() - 10.0, row.center().y), Align::Max, &when, w::font(12.0), s::TEXT_DIM).left();
                    let name = s::cut_path(ui.painter(), &f.name, egui::TextFormat::simple(w::font(13.0), s::TEXT), end - 12.0 - row.left());
                    s::galley(ui.painter(), row.left_center(), Align::Min, name, s::TEXT);
                }
            });
        }
        if let Some(props) = &mut self.props && delete.is_some() {
            props.steam.delete_saves = delete;
        }
    }

    /// Asks before anything leaves the cloud: other PCs lose it too.
    fn steam_delete_saves(&mut self, ui: &Ui, ctx: &mut Ctx, game: &Game) {
        let Some((names, what)) = self.props.as_ref().and_then(|p| p.steam.delete_saves.clone()) else { return };
        let modal = w::modal(ui.ctx(), Id::unique("steam-delete-saves")).show(ui.ctx(), |ui| {
            ui.set_width(s::dialog_width(ui.ctx(), 520.0));
            s::dialog_title(ui, &t!("Delete {what} from Steam Cloud?", what = what), true);
            s::dialog_text(ui, t!("Your other PCs won't get it any more. The copy on this PC stays, and Aurora won't upload it again."));
            s::dialog_buttons(ui, &[(t!("Delete"), Look::Red, true), (t!("Cancel"), Look::Grey, true)])
        });
        match (modal.inner, &game.installed) {
            (Some(0), Some(g)) => ctx.send(Command::CloudDelete { app_id: game.id, install_dir: g.install_dir.clone(), names }),
            (None, _) if !modal.should_close() => return,
            _ => {}
        }
        if let Some(props) = &mut self.props {
            props.steam.delete_saves = None;
        }
    }

    // ---------- updates ----------

    fn steam_rules(&mut self, ui: &mut Ui, ctx: &mut Ctx, game: &Game) {
        let now = self.steam_choices(game.id);
        let auto = self.flags.as_ref().is_none_or(|f| f.lock().unwrap().auto_updates);
        let (at_start, by_itself) = (t!("Only when I launch the game"), t!("Let Steam decide when to update|settings"));
        // "Use global setting: Wait until I launch the game", with the first part softer.
        let combined = t!("{choice}: {rule}", choice = t!("Use global setting"), rule = "");
        let list = [
            Rule { value: 0, lead: combined, title: if auto { by_itself } else { at_start }, about: t!("Set from Settings > Downloads") },
            Rule { value: 1, lead: String::new(), title: at_start, about: "" },
            Rule { value: 3, lead: String::new(), title: by_itself, about: t!("With the updates of the other games") },
            Rule { value: 2, lead: String::new(), title: t!("Immediately download updates"), about: t!("This game goes ahead of the other downloads") },
        ];
        if on_the_disk(ctx, game) {
            s::card(ui, |ui| {
                s::text(ui, t!("Automatic Updates"), 14.0, 18.0, s::TEXT);
                ui.add_space(6.0);
                let rect = Rect::from_min_size(ui.cursor().min, vec2(ui.available_width(), 50.0));
                if let Some(rule) = rules(ui, rect, now.auto_update, &list) {
                    self.settings_mut(game.id).auto_update = rule;
                    self.auto_update(ctx);
                }
            });
            ui.add_space(22.0);
        }

        let also = ctx.with_ext("downloads", |d: &mut crate::builtin::downloads::Downloads, _| d.tv_settings().while_playing).unwrap_or_default();
        let usual = if also { t!("Keep downloading while I play") } else { t!("Pause downloads while I play") };
        let list = [
            Rule { value: 0, lead: String::new(), title: usual, about: t!("(Per my global Aurora settings)") },
            Rule { value: 1, lead: String::new(), title: t!("Always allow background downloads"), about: "" },
            Rule { value: 2, lead: String::new(), title: t!("Never allow background downloads"), about: "" },
        ];
        s::card(ui, |ui| {
            s::text(ui, t!("Background Downloads"), 14.0, 18.0, s::TEXT);
            ui.add_space(6.0);
            // The list is as wide as its choice, and the question gets the rest.
            let row = ui.available_rect_before_wrap();
            let shown = list.iter().find(|r| r.value == now.background).unwrap_or(&list[0]);
            let wide = (rule_width(ui, shown) + 57.0).min(row.width() - 104.0);
            let question = t!("May Aurora go on downloading while {game} runs?", game = game.name);
            let mut side = ui.new_child(UiBuilder::new().id_salt("question").max_rect(row.with_max_x(row.right() - wide - 6.0)));
            side.add_space(4.0);
            s::text(&mut side, &question, 13.0, 18.0, s::TEXT_DIM);
            let height = (side.min_rect().height() + 8.0).max(50.0);
            let field = Rect::from_min_size(pos2(row.right() - wide, row.top()), vec2(wide, height));
            if let Some(rule) = rules(ui, field, now.background, &list) {
                self.set_game_background_downloads(game.id, rule);
            }
            ui.advance_cursor_after_rect(row.with_max_y(row.top() + height));
        });

        ui.add_space(10.0);
        let line = |ui: &mut Ui, text: String| _ = s::text(ui, &text, 14.0, 24.0, SOFT);
        line(ui, t!("App ID: {id}", id = game.id));
        let Some(g) = &game.installed else { return };
        let (build, _) = local::manage::installed_build(g);
        if build > 0 {
            line(ui, t!("Build ID: {id}", id = build));
        }
        if let Some(time) = g.last_updated {
            let there = crate::bigpicture::system::local_time(time);
            line(ui, t!("Files last updated: {day} at {time}", day = ui::date(there), time = crate::steam::clock(there)));
        }
    }

    // ---------- files ----------

    fn steam_files(&mut self, ui: &mut Ui, ctx: &mut Ctx, game: &Game) {
        let coming = match super::super::setup_state(ctx, game.id, game.installed.is_some()) {
            super::super::Setup::Downloading(d) if game.installed.is_none() => Some(d),
            _ => None,
        };
        let installed = game.installed.as_ref();
        let folder = installed.map(|g| g.install_dir.clone()).or_else(|| coming.as_ref()?.install_dir.clone());
        let size = installed.map(|g| g.size_on_disk).or_else(|| coming.as_ref().map(|d| d.disk_done)).unwrap_or(0);
        let Some(props) = &mut self.props else { return };
        let drive = folder.as_ref().and_then(|f| props.steam.folders.get(ctx).iter().find(|d| f.starts_with(&d.path)).cloned());

        let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 38.0), Sense::hover());
        let mut side = ui.new_child(UiBuilder::new().max_rect(row).layout(Layout::right_to_left(Align::Min)));
        if let Some(folder) = folder.filter(|f| f.exists())
            && s::card_button(&mut side, t!("Browse…|steam")).on_hover_text(folder.display().to_string()).clicked()
        {
            local::open_folder(&folder);
        }
        let end = side.min_rect().left() - 12.0;
        let name = s::line(ui.painter(), pos2(row.left(), row.center().y), Align::Min, t!("Size of installation:"), w::font(14.0), s::TEXT_DIM);
        let size = ui::bytes_short(size, 2);
        let value = if drive.is_some() { t!("{size} on {drive}", size = size, drive = "\n") } else { size };
        // A drive without a name is a path, which is cut at its start.
        let format = egui::TextFormat::simple(w::font_medium(14.0), s::BLUE);
        let (before, after) = value.split_once('\n').unwrap_or((&value, ""));
        let [before, after] = [before, after].map(|text| ui.painter().layout_no_wrap(text.to_owned(), format.font_id.clone(), s::BLUE));
        let room = end - name.right() - 5.0 - before.size().x - after.size().x;
        let drive = drive.map(|d| d.shown(ui.painter(), format, room));
        let mut at = pos2(name.right() + 5.0, row.center().y);
        for part in [Some(before), drive, Some(after)].into_iter().flatten() {
            at.x = s::galley(ui.painter(), at, Align::Min, part, s::BLUE).right();
        }
        ui.add_space(20.0);

        let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
        ui.painter().rect_filled(line, SQUARE, sunken());
        let [backup, backup_button, elsewhere, check, check_button] = file_words(game.owned.as_ref().map_or("game", |o| &o.kind));
        let busy = installed.is_none() || self.steam_held(ctx, game.id) || ctx.state.downloads.get(&game.id).is_some_and(|d| !matches!(d.phase, model::DownloadPhase::Done | model::DownloadPhase::Failed));
        // A backup or a move that goes on is followed and called off in its dialog.
        let (moving, backing_up) = (ctx.state.moving.get(&game.id), ctx.state.backing_up.get(&game.id));
        let mut dialog = None;
        if file_card(ui, backup, Some("4593-5CB7-DC3C-64F0"), backup_button, !busy || backing_up.is_some()) {
            dialog = installed.map(|g| StorageDialog::Backup(BackupDialog::new(g.clone(), game.name.clone())));
        }
        if file_card(ui, elsewhere, None, t!("Move install folder"), !busy || moving.is_some()) {
            dialog = installed.map(|g| StorageDialog::Move(MoveDialog::new(g.clone(), game.name.clone(), ctx)));
        }
        let checking = ctx.state.downloads.get(&game.id).filter(|d| d.verifying());
        let start = checking.is_none() && file_card(ui, check, Some("0C48-FCBD-DA71-93EB"), check_button, !busy);
        let Some(props) = &mut self.props else { return };
        props.storage_dialog = dialog.or(props.storage_dialog.take());
        if start && let Some(g) = installed {
            props.steam.checked = true;
            self.reports.remove(&game.id);
            ctx.send(Command::VerifyGame { game: g.clone(), steam_root: ctx.local.steam_root.clone() });
            return;
        }
        let state = if moving.is_some() {
            t!("Moving content for “{name}”…", name = game.name)
        } else if let Some(b) = backing_up {
            t!("Backing up game files… {pct}%", pct = (100.0 * b.fraction()) as u32)
        } else if let Some(d) = checking {
            t!("Verifying integrity of files… {percent} %", percent = (100.0 * d.fraction()) as u32)
        } else if let Some(r) = self.reports.get(&game.id).filter(|r| props.steam.checked && !r.cancelled && r.files > 0) {
            match r.missing.len() + r.corrupt.len() {
                0 => t!("All {n} files successfully validated", n = r.files),
                bad => t!("{n} files did not pass the check and will be downloaded again.", n = bad),
            }
        } else {
            return;
        };
        ui.add_space(14.0);
        s::text(ui, &state, 14.0, 20.0, s::TEXT_DIM);
    }

    // ---------- versions ----------

    fn steam_versions(&mut self, ui: &mut Ui, ctx: &mut Ctx, game: &Game) {
        let there = game.installed.as_ref().map(|g| local::manage::installed_build(g).1).filter(|b| !b.is_empty()).unwrap_or_else(|| "public".into());
        let chosen = self.private_version(ctx, game.id).or_else(|| Some(self.steam_choices(game.id).branch).filter(|b| !b.is_empty())).unwrap_or_else(|| there.clone());
        // A card whose text begins at its edge.
        let (label, about) = (t!("Selected Game Version"), t!("The game's developer offers these versions. They can be unstable tests or old releases, so choose with care."));
        let ground = ui.painter().add(egui::Shape::Noop);
        let top = ui.cursor().min;
        s::text(ui, label, 14.0, 18.0, s::TEXT);
        ui.add_space(4.0);
        s::text(ui, about, 13.0, 18.0, s::TEXT_DIM);
        let card = Rect::from_min_max(top, pos2(top.x + ui.available_width(), ui.cursor().top()));
        ui.painter().set(ground, egui::Shape::rect_filled(card, 2.0, s::CARD));
        ui.add_space(20.0);

        let (head, _) = ui.allocate_exact_size(vec2(ui.available_width(), 45.0), Sense::hover());
        let p = ui.painter().clone();
        p.rect_filled(head, SQUARE, s::MENU);
        let title = |at, align, text: &str, color| s::line(&p, at, align, &text.to_uppercase(), w::font_medium(13.0), color);
        title(pos2(head.left() + 41.0, head.center().y), Align::Min, t!("Name & Description"), LABEL);
        title(pos2(head.right() - 8.0, head.center().y), Align::Max, t!("Last Updated"), s::TEXT_DIM);
        ui.add_space(4.0);

        let held = self.steam_held(ctx, game.id);
        let mut picked = None;
        let table = ui.cursor().min;
        ui.add_space(1.0);
        for (i, branch) in versions(game.owned.as_ref(), &chosen).into_iter().enumerate() {
            let public = branch.name == "public";
            let name = if public { t!("Default Public Version") } else { &branch.name };
            let about = if public { t!("The version most people play") } else { &branch.description };
            let row = ui.cursor().min;
            let wide = ui.available_width();
            let day = if branch.updated > 0 { ui::date(branch.updated) } else { String::new() };
            let day = p.layout_no_wrap(day, w::font(13.0), s::TEXT_DIM);
            let mut job = egui::text::LayoutJob::simple(about.to_owned(), w::font(13.0), LABEL, wide - 41.0 - day.size().x - 24.0);
            job.sections[0].format.line_height = Some(19.0);
            let about = p.layout_job(job);
            let height = 35.0 + if about.text().is_empty() { 0.0 } else { about.size().y };
            let (rect, resp) = ui.allocate_exact_size(vec2(wide, height), if held { Sense::hover() } else { Sense::click() });
            let on = branch.name == chosen;
            resp.widget_info(|| WidgetInfo::selected(Role::RadioButton, !held, on, name));
            debug_assert_eq!(rect.min, row);
            let inside = rect.shrink2(vec2(1.0, 0.0));
            p.rect_filled(inside, SQUARE, if i % 2 == 0 { hex(0x2c303a) } else { s::CARD });
            if on {
                p.rect_filled(inside.with_max_x(inside.left() + 3.0), SQUARE, hex(0x1c9fff));
            }
            let dot = pos2(rect.left() + 19.5, rect.center().y + 1.5);
            p.circle_filled(dot, 6.5, if on { hex(0x0075ff) } else { hex(0x767676) });
            p.circle_filled(dot, 5.5, Color32::WHITE);
            if on {
                p.circle_filled(dot, 3.9, hex(0x0075ff));
            }
            let left = rect.left() + 42.0;
            let bold = s::cut(&p, name, w::font_bold(13.0), LABEL, rect.right() - left - day.size().x - 24.0);
            s::galley(&p, pos2(left, rect.top() + 17.5), Align::Min, bold, LABEL);
            p.galley(pos2(left, rect.top() + 26.0), about, LABEL);
            s::galley(&p, pos2(rect.right() - 9.0, rect.center().y), Align::Max, day, s::TEXT_DIM);
            s::focus(ui, &resp, inside.shrink(2.0), 2.0);
            if !held && resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() && !on {
                picked = Some(branch.name.clone());
            }
        }
        ui.add_space(1.0);
        let table = Rect::from_min_max(table, pos2(table.x + ui.available_width(), ui.cursor().top()));
        p.rect_stroke(table, SQUARE, Stroke::new(1.0, EDGE), egui::StrokeKind::Inside);
        if self.private_version(ctx, game.id).is_some() {
            ui.add_space(10.0);
            s::text(ui, crate::builtin::library::private::why(), 13.0, 18.0, s::TEXT_DIM);
        }
        if let Some(branch) = picked {
            // Back to what is on the disk there is nothing to fetch, but for a download of the other version.
            let idle = branch == there && !ctx.state.downloads.contains_key(&game.id) && !ctx.state.download_queue.contains(&game.id);
            let before = self.steam_choices(game.id);
            self.set_game_branch(game.id, branch, &there);
            if !idle {
                self.steam_apply(ctx, game, before);
            }
        }
    }

    // ---------- controller ----------

    fn steam_input(&mut self, ui: &mut Ui, game: &Game) {
        s::text(ui, t!("With Steam Input you can play any Steam game with any controller, and change the controller's configuration."), 14.0, 20.0, s::TEXT_DIM);
        ui.add_space(10.0);
        let sentence = t!("The {link} has more details and lets you remap your controller.");
        let (before, after) = sentence.split_once("{link}").unwrap_or((sentence, ""));
        let open = ui.scope(|ui| {
            ui.spacing_mut().interact_size.y = 20.0;
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = Vec2::ZERO;
                let words = |ui: &mut Ui, text: &str| {
                    for word in text.split_inclusive(' ') {
                        ui.label(egui::RichText::new(word).font(w::font(14.0)).color(s::TEXT_DIM).line_height(Some(20.0)));
                    }
                };
                words(ui, before);
                let clicked = link(ui, t!("Controller Configurator"), 20.0).clicked();
                words(ui, after);
                clicked
            }).inner
        });
        if open.inner {
            self.steam_layout_of(game.id);
        }
        ui.add_space(5.0);

        let mut choice = self.steam_choices(game.id).controller;
        let options = [(2, t!("Disable Steam Input")), (0, t!("Use default settings")), (1, t!("Enable Steam Input"))];
        if s::setting(ui, &t!("Override for {game}", game = game.name), t!("(Changing requires restart of game)"), |ui| s::choose(ui, &mut choice, &options)) {
            self.set_game_controller(game.id, choice);
        }

        // What that means for each kind of controller.
        use client::ControllerFamily as Family;
        let families = client::controller_settings().families;
        let connected = client::poll_controllers().controllers;
        let kinds = [(Family::Xbox, t!("Xbox Controller")), (Family::PlayStation, t!("PlayStation")), (Family::SwitchPro, t!("Nintendo Switch")), (Family::Generic, t!("Generic Controller"))];
        ui.add_space(4.0);
        let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 20.0), Sense::hover());
        let p = ui.painter().clone();
        s::line(&p, pos2(row.left() + 20.0, row.center().y), Align::Min, t!("Steam Input status:"), w::font(14.0), s::TEXT_DIM);
        ui.add_space(5.0);
        let (table, ground) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0 * kinds.len() as f32 + 5.0), Sense::hover());
        let table = table.with_min_x(table.left() + 20.0);
        p.rect_filled(table, 3.0, Color32::from_rgba_unmultiplied(0x3b, 0x3f, 0x48, 0x33));
        let names = kinds.map(|(_, name)| p.layout_no_wrap(name.to_owned(), w::font(14.0), s::TEXT_DIM));
        let second = table.left() + 31.0 + names.iter().map(|n| n.size().x).fold(0.0, f32::max).ceil() + 20.0;
        for (i, ((family, name), text)) in kinds.into_iter().zip(names).enumerate() {
            let y = table.top() + 18.0 + 30.0 * i as f32;
            if connected.iter().any(|c| c.family == family) {
                let dot = pos2(table.left() + 19.0, y);
                p.circle_filled(dot, 4.0, hex(0x3a7fd5));
                let spot = Rect::from_center_size(dot, Vec2::splat(12.0));
                ui.interact(spot, ground.id.with(name), Sense::hover()).on_hover_text(t!("Connected|steam"));
            }
            s::galley(&p, pos2(table.left() + 31.0, y), Align::Min, text, s::TEXT_DIM);
            let on = families.is_enabled(family);
            let (state, reason) = match choice {
                2 => (t!("Disabled|input"), t!(", per-game override")),
                // The switches of the settings count for a game that turns it on, too.
                1 if on => (t!("Enabled|input"), t!(", per-game override")),
                0 if on => (t!("Enabled|input"), t!(", general setting")),
                1 => (t!("Disabled|input"), t!(", general setting")),
                _ => continue,
            };
            let state = s::line(&p, pos2(second, y - 3.0), Align::Min, state, w::font(14.0), LABEL);
            s::line(&p, pos2(state.right(), y - 3.0), Align::Min, reason, w::font(14.0), s::TEXT_DIM);
        }
    }

    // ---------- DLC ----------

    fn steam_dlc_list(&self, ctx: &Ctx, game: &Game) -> Vec<Dlc> {
        let now = self.steam_choices(game.id);
        let here: HashSet<AppId> = game.installed.iter().flat_map(local::manage::installed_depots).filter_map(|d| d.dlc_app).collect();
        // The size of each DLC with files. Some games have hundreds.
        let mut sizes: HashMap<AppId, u64> = HashMap::new();
        for depot in game.owned.iter().flat_map(|o| &o.depots) {
            if let Some(id) = depot.dlc_app {
                *sizes.entry(id).or_default() += depot.manifest("public").map_or(0, |m| m.1);
            }
        }
        dlc_of(ctx, game.id).map(|d| {
            let (id, content) = (d.app_id, sizes.contains_key(&d.app_id));
            // What is on the disk counts, until another choice is made. Before
            // an install all DLC is taken that was not turned off.
            let on = if game.installed.is_some() && content {
                here.contains(&id) && !now.disabled_dlc.contains(&id) || now.enabled_dlc.contains(&id)
            } else {
                !now.disabled_dlc.contains(&id)
            };
            Dlc { id, name: d.name.clone(), pictured: d.store_assets, on, content, added: d.acquired_at.unwrap_or(0), size: sizes.get(&id).copied().unwrap_or(0) }
        }).collect()
    }

    fn steam_dlc_table(&mut self, ui: &mut Ui, ctx: &mut Ctx, game: &Game) {
        // This page has no bar at its side, and uses that place.
        let page = ui.max_rect().with_max_x(ui.max_rect().right() + 14.0);
        let page = page.with_max_y(page.bottom() - 24.0);
        let mut list = self.steam_dlc_list(ctx, game);
        let held = self.steam_held(ctx, game.id);
        let Some(props) = &mut self.props else { return };

        // The field is a little narrower than the button, which has the larger margin.
        let half = (page.width() - 20.0) / 2.0;
        let store = Rect::from_min_size(page.min, vec2((half + 14.0).round(), 42.0));
        let clicked = at(ui, "store", store, |ui| s::button_sized(ui, t!("View more in Store"), Look::Card, 42.0, 13.0, store.width())).clicked();
        let field = Rect::from_min_max(pos2(store.right() + 20.0, page.top()), pos2(page.right(), page.top() + 42.0));
        at(ui, "search", field, |ui| s::input(ui, &mut props.dlc_search, t!("Search…"), field.width(), false));

        let q = props.dlc_search.trim().to_lowercase();
        list.retain(|d| model::contains_ignore_case(&d.name, &q));
        sort_dlc(&mut list, props.steam.dlc_order);

        let table = page.with_min_y(page.top() + 62.0);
        let p = ui.painter().clone();
        p.rect_filled(table, SQUARE, s::CARD);
        let head = Rect::from_min_size(table.min + vec2(1.0, 1.0), vec2(table.width() - 2.0, 39.0));
        p.rect_filled(head, SQUARE, s::MENU);
        // Each column is as wide as its title or its widest text.
        let titles = [(Column::Install, t!("Install|steam")), (Column::Name, t!("Name")), (Column::Added, t!("Added")), (Column::Size, t!("Size"))];
        let wide = |text: &str, font| p.layout_no_wrap(text.to_owned(), font, LABEL).size().x.ceil();
        let title = |i: usize| wide(&titles[i].1.to_uppercase(), w::font_medium(13.0)) + 28.0;
        let day = |d: &Dlc| if d.added > 0 { ui::date(d.added) } else { String::new() };
        let size = |d: &Dlc| if d.size > 0 { ui::bytes_short(d.size, 2) } else { String::new() };
        let widest = |text: &dyn Fn(&Dlc) -> String| list.iter().map(|d| wide(&text(d), w::font(13.0)) + 16.0).fold(0.0, f32::max);
        let (first, third, fourth) = (title(0), title(2).max(widest(&day)), title(3).max(widest(&size)));
        let xs = [head.left(), head.left() + first, head.right() - fourth - third, head.right() - fourth, head.right()];
        for (i, (by, label)) in titles.into_iter().enumerate() {
            let (now, up) = props.steam.dlc_order;
            let spot = head.with_min_x(xs[i]).with_max_x(xs[i + 1]);
            if column(ui, spot, label, (now == by).then_some(up)) {
                props.steam.dlc_order = (by, now != by || !up);
            }
        }

        let (mut open, mut ticked) = (None, None);
        let body = table.with_min_y(head.bottom()).shrink2(vec2(1.0, 0.0)).with_max_y(table.bottom() - 1.0);
        let mut inner = ui.new_child(UiBuilder::new().id_salt("dlc").max_rect(body));
        inner.spacing_mut().item_spacing.y = 0.0;
        egui::ScrollArea::vertical().auto_shrink(false).show_rows(&mut inner, DLC_ROW, list.len(), |ui, rows| {
            for d in &list[rows] {
                let (row, _) = ui.allocate_exact_size(vec2(body.width(), DLC_ROW), Sense::hover());
                if tick(ui, d.id.into(), pos2((xs[0] + xs[1]) / 2.0, row.center().y), d.on, &d.name, !held).clicked() {
                    ticked = Some((d.id, !d.on, d.content));
                }
                if dlc_name(ui, row.with_min_x(xs[1]).with_max_x(xs[2]), game.id, d.id, &d.name, d.pictured) {
                    open = Some(d.id);
                }
                for (x, text) in [(xs[2], day(d)), (xs[3], size(d))] {
                    s::line(ui.painter(), pos2(x + 8.0, row.center().y), Align::Min, &text, w::font(13.0), s::TEXT_DIM);
                }
            }
        });
        p.rect_stroke(table, SQUARE, Stroke::new(1.0, EDGE), egui::StrokeKind::Inside);

        if clicked {
            self.steam_go(ctx, "store", format!("app:{}", game.id));
        }
        if let Some(id) = open {
            self.steam_go(ctx, "store", format!("app:{id}"));
        }
        if let Some((id, on, content)) = ticked {
            let before = self.steam_choices(game.id);
            self.toggle_game_dlc(game.id, id, on);
            if content {
                self.steam_apply(ctx, game, before);
            }
        }
    }

    // ---------- privacy ----------

    /// Steam records a game that it starts itself, so the choice here is the
    /// launch route. What it records is set in Steam: that can't be read or
    /// changed from here.
    fn steam_recording(&mut self, ui: &mut Ui, ctx: &mut Ctx, game: &Game) {
        let help = t!("Recording itself is switched on in Steam's settings, under Game Recording. What was recorded is shown here, also while Steam is closed.");
        if s::setting(ui, t!("Game Recording"), help, |ui| s::card_button(ui, t!("View Recordings")).clicked()) {
            ctx.navigate("screenshots", Some(format!("{}/recording", game.id)));
        }
        let now = self.steam_choices(game.id);
        let chosen = now.launch_route == client::LaunchRoute::OfficialSteam;
        // Without that choice it goes to Steam too when it has anti-cheat, or when the settings say so for all games.
        // shortcut: only known of a game that is installed.
        let mode = || client::launch_mode_peek(game.owned.as_ref()?, &game.installed.as_ref()?.install_dir);
        let anyway = !chosen && matches!(mode(), Some(client::LaunchMode::OfficialSteam { .. }));
        let help = if anyway { t!("This game starts through the official Steam client in any case, so Steam can record it.") } else { t!("The game then starts through the official Steam client, which can record it. Otherwise Steam doesn't take part in the start and nothing is recorded.") };
        let mut on = chosen || anyway;
        if ui.add_enabled_ui(!anyway, |ui| s::setting_switch(ui, t!("Record with Steam"), help, &mut on)).inner {
            if on {
                self.settings_mut(game.id).route_before = now.launch_route;
            }
            self.set_game_launch_route(game.id, if on { client::LaunchRoute::OfficialSteam } else { now.route_before });
        }
    }

    fn steam_privacy(&mut self, ui: &mut Ui, ctx: &mut Ctx, game: &Game) {
        let app = game.id;
        let mut hidden = self.hidden.contains(&app);
        if s::setting_switch(ui, t!("Hide in library"), t!("Takes the game out of the lists of your library. You find it again under \"View\", \"Hidden Games\"."), &mut hidden) {
            self.toggle_hidden(ctx, app);
        }
        let mut dlc: Vec<&OwnedApp> = dlc_of(ctx, app).collect();
        // Kept by Steam, so only there while connected and Steam gives the list.
        let private = ctx.state.app_private(app);
        let mut help = t!("Nobody else sees what you do in this game. You do not appear as In-Game, your Steam Community profile leaves the game out, and your friends' activity feeds show nothing about it.").to_owned();
        if private.is_none() {
            help = format!("{help}\n{}", t!("You can only change this while online."));
        }
        let mut on = private.unwrap_or_default();
        let changed = ui.add_enabled_ui(private.is_some(), |ui| s::setting_switch(ui, t!("Mark as Private"), &help, &mut on)).inner;
        if changed {
            set_private(ctx, app, on);
        }
        if private.is_none() || dlc.is_empty() {
            return;
        }

        // The DLC, on the same card.
        let of = |d: &OwnedApp| ctx.state.app_private(d.app_id).unwrap_or_default();
        let same = dlc.iter().all(|d| of(d) == on);
        let text = match dlc.iter().filter(|d| of(d)).count() {
            0 => t!("None of your DLC for this game is private. You can also decide this for each DLC."),
            n if n == dlc.len() => t!("All of your DLC for this game is private. You can also decide this for each DLC."),
            _ => t!("You chose which DLC of this game is private."),
        };
        let Some(props) = &mut self.props else { return };
        let open = props.steam.private_dlc.unwrap_or(!same);
        ui.add_space(-6.0);
        let joint = Rect::from_min_size(ui.cursor().min - vec2(0.0, 4.0), vec2(ui.available_width(), 8.0));
        s::card(ui, |ui| {
            let row = ui.available_rect_before_wrap();
            let button = Rect::from_min_size(pos2(row.right() - 32.0, row.top() + 2.0), vec2(32.0, 28.0));
            let mut words = ui.new_child(UiBuilder::new().max_rect(row.with_min_x(row.left() + 20.0).with_max_x(button.left() - 12.0)));
            s::text(&mut words, text, 12.0, 16.0, SOFT);
            let resp = ui.interact(button, ui.scope_id().with("unfold"), Sense::click());
            resp.widget_info(|| WidgetInfo::selected(Role::Button, true, open, t!("DLC|steam")));
            ui.painter().rect_filled(button, 2.0, if resp.hovered() { hex(0x464d58) } else { s::MENU });
            glyphs::paint(ui, Rect::from_center_size(button.center() - vec2(0.0, 1.0), Vec2::splat(16.0)), if open { glyphs::FOLD } else { glyphs::UNFOLD }, LABEL);
            s::focus(ui, &resp, button, 2.0);
            if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                props.steam.private_dlc = Some(!open);
            }
            ui.allocate_space(vec2(row.width(), words.min_rect().height().max(32.0)));
            if !open {
                return;
            }
            dlc.sort_by(|a, b| of(b).cmp(&of(a)).then_with(|| model::cmp_ignore_case(&a.name, &b.name)));
            for d in dlc {
                let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), DLC_ROW), Sense::hover());
                if tick(ui, d.app_id.into(), pos2(line.left() + 31.0, line.center().y), of(d), &d.name, true).clicked() {
                    ctx.send(Command::SetAppsPrivate { app_ids: vec![d.app_id], private: !of(d) });
                }
                if dlc_name(ui, line.with_min_x(line.left() + 54.0), app, d.app_id, &d.name, d.store_assets) {
                    ctx.navigate("store", Some(format!("app:{}", d.app_id)));
                    self.steam.to_main = true;
                }
            }
        });
        ui.painter().rect_filled(joint, SQUARE, s::CARD);
    }

    // ---------- customization ----------

    fn steam_customization(&mut self, ui: &mut Ui, ctx: &mut Ctx, game: &Game) {
        s::group_title(ui, t!("Artwork"));
        let music = game.owned.as_ref().is_some_and(|o| o.kind == "music");
        let mut kinds = vec![("capsule", t!("Cover"), t!("Collections and shelves show the cover. It looks best at 600x900 pixels."))];
        if !music {
            kinds.extend([
                ("hero", t!("Background"), t!("The top of the game's page shows the background. It looks best at 3840x1240 pixels.")),
                ("logo", t!("Logo"), t!("The logo sits on the background of the game's page. To move it, go there and right-click the background. It looks best 1280 pixels wide or 720 pixels tall.")),
                ("header", t!("Wide Cover"), t!("Wide cover images are displayed on the first game of a shelf with the games played last. Ideal size is 920x430 pixels.")),
            ]);
        }
        for (kind, label, help) in kinds {
            self.steam_artwork(ui, ctx, game, kind, label, help);
        }
        s::group_title(ui, t!("Miscellaneous"));
        let mut name = self.steam_choices(game.id).sort_name;
        let help = t!("This name is never shown. Your library sorts the game by it instead of by the displayed name, so you can place the game where you want among the others.");
        if s::setting(ui, t!("Custom Sort Name"), help, |ui| s::input(ui, &mut name, "", 195.0, false).changed()) {
            self.settings_mut(game.id).sort_name = name;
        }
    }

    /// One picture of a game, with the buttons to replace it.
    fn steam_artwork(&mut self, ui: &mut Ui, ctx: &mut Ctx, game: &Game, kind: &'static str, label: &str, help: &str) {
        let own = custom_art(game.id, kind);
        let mut change = None;
        s::card(ui, |ui| {
            let row = ui.available_rect_before_wrap();
            let mut side = ui.new_child(UiBuilder::new().max_rect(row).layout(Layout::right_to_left(Align::Min)));
            side.spacing_mut().item_spacing.x = 4.0;
            if side.add_enabled_ui(own.is_some(), |ui| s::card_button(ui, t!("Reset"))).inner.clicked() {
                change = Some(false);
            }
            if s::card_button(&mut side, t!("Change")).clicked() {
                change = Some(true);
            }
            // The picture takes two fifths of what the buttons leave.
            let room = side.min_rect().left() - 12.0 - row.left();
            let wide = (0.4 * room).round();
            s::text(ui, label, 14.0, 18.0, s::TEXT);
            ui.add_space(4.0);
            let top = ui.cursor().top();
            let high = match kind {
                "capsule" => wide * 1.5,
                "hero" => wide * 1240.0 / 3840.0,
                _ => wide * 215.0 / 460.0,
            };
            let mut text = ui.new_child(UiBuilder::new().id_salt("help").max_rect(row.with_min_y(top).with_min_x(row.left() + wide + 10.0).with_max_x(row.left() + room)));
            let lines = s::lines(&text, help, 13.0, 18.0, s::TEXT_DIM).size().y;
            let block = lines.max(high);
            text.add_space(((block - lines) / 2.0).round());
            s::text(&mut text, help, 13.0, 18.0, s::TEXT_DIM);
            let place = Rect::from_center_size(pos2(row.left() + wide / 2.0, top + block / 2.0), vec2(wide, high));
            // Steam has no pictures of a game that is not from there.
            let web = |url: fn(AppId) -> String| if game.custom.is_none() { url(game.id) } else { String::new() };
            let header = web(art::header);
            let drawn = match (kind, own) {
                ("capsule", None) if game.custom.is_none() => {
                    let cover = capsule_for(game.id, &ctx.local.steam_root, ctx.state.steam_id, &ctx.local.accounts);
                    w::paint_capsule_first(ui, place, &[&cover, &header], SQUARE)
                }
                ("logo", own) => w::paint_contain(ui, place, &own.unwrap_or_else(|| web(art::logo)), egui::Align2::CENTER_CENTER),
                (_, Some(own)) => w::paint_cover(ui, place, &own, SQUARE),
                ("hero", None) => w::paint_cover_first(ui, place, &[&web(art::hero), &header], SQUARE),
                _ => w::paint_cover(ui, place, &header, SQUARE),
            };
            if !drawn && kind != "logo" {
                ui.painter().rect_filled(place, SQUARE, hex(0x1e2229));
            }
            ui.advance_cursor_after_rect(row.with_max_y(top + block.round()));
        });
        if let Some(new) = change {
            self.steam_replace_art(ctx, game.id, kind, new);
        }
    }

    // ---------- non-Steam game ----------

    /// Its name, the program, the folder that starts in and its options.
    fn steam_shortcut(&mut self, ui: &mut Ui, ctx: &mut Ctx, i: usize) {
        let id = self.custom[i].id;
        let (Some(props), Some(g)) = (&mut self.props, self.custom.get_mut(i)) else { return };
        let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 64.0), Sense::hover());
        let picture = Rect::from_min_size(row.min, Vec2::splat(64.0));
        let resp = ui.interact(picture, ui.scope_id().with("icon"), Sense::click());
        resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, t!("Choose Icon")));
        let k = ui.ctx().animate_bool_with_time(resp.id.with("over"), resp.hovered(), 0.1);
        let own = custom_art(id, "icon").or_else(|| custom_art(id, "capsule")).unwrap_or_default();
        let p = ui.painter_at(picture);
        p.rect_filled(picture, SQUARE, s::MENU);
        let mut inside = ui.new_child(UiBuilder::new().max_rect(picture));
        inside.set_clip_rect(picture.intersect(ui.clip_rect()));
        if own.is_empty() || !w::paint_cover(&inside, picture.scale_from_center(1.0 + 0.1 * k), &own, SQUARE) {
            glyphs::paint(&inside, picture.shrink(18.0 - 3.0 * k), glyphs::PAD, s::TEXT_DIM);
        }
        s::focus(ui, &resp, picture, 2.0);
        let icon = resp.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(t!("Choose Icon")).clicked();
        let field = Rect::from_min_max(pos2(picture.right() + 10.0, row.top() + 14.0), pos2(row.right(), row.top() + 56.0));
        // It may be empty for a moment.
        let name = props.name_edit.get_or_insert_with(|| g.name.clone());
        if at(ui, "name", field, |ui| s::input(ui, name, "", field.width(), false)).changed() && !name.trim().is_empty() {
            g.name = name.trim().to_owned();
        }

        let title = |ui: &mut Ui, text: &str| {
            let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), 21.0), Sense::hover());
            let text = s::capitals(ui.painter(), text, w::font_medium(15.0), 0.5, s::TEXT_DIM);
            s::galley(ui.painter(), line.left_center(), Align::Min, text, s::TEXT_DIM);
            ui.add_space(6.0);
        };
        // A path, and the button that picks one.
        let path = |ui: &mut Ui, value: &mut String, hint: &str| {
            ui.allocate_ui_with_layout(vec2(ui.available_width(), 42.0), Layout::right_to_left(Align::Min), |ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                let clicked = s::button_sized(ui, t!("Browse…|steam"), Look::Card, 42.0, 13.0, 0.0).clicked();
                s::input(ui, value, hint, ui.available_width(), false);
                clicked
            }).inner
        };
        rule(ui, 20.0);
        title(ui, t!("Target"));
        let program = path(ui, &mut g.exe, "");
        let folder = std::path::Path::new(g.exe.trim().trim_matches('"')).parent().map(std::path::Path::to_path_buf).unwrap_or_default();
        ui.add_space(10.0);
        title(ui, t!("Start In"));
        let start = path(ui, &mut g.start_dir, &folder.display().to_string());
        rule(ui, 20.0);
        title(ui, t!("Launch Options"));
        s::input(ui, &mut g.args, "", ui.available_width(), false);

        if program && let Some(file) = rfd::FileDialog::new().set_directory(&folder).pick_file() {
            g.exe = file.display().to_string();
        }
        if start && let Some(dir) = rfd::FileDialog::new().set_directory(&folder).pick_folder() {
            g.start_dir = dir.display().to_string();
        }
        if icon {
            self.steam_replace_art(ctx, id, "icon", true);
        }
    }
}

/// A DLC with its picture, in `rect` of its row. True when it was clicked.
fn dlc_name(ui: &mut Ui, rect: Rect, game: AppId, id: AppId, name: &str, pictured: bool) -> bool {
    let resp = ui.interact(rect.shrink(8.0), ui.scope_id().with(("dlc", id)), Sense::click());
    resp.widget_info(|| WidgetInfo::labeled(Role::Link, true, name));
    let picture = Rect::from_min_size(pos2(rect.left() + 8.0, rect.center().y - 21.0), vec2(90.0, 42.0));
    dlc_picture(ui, picture, id, game, pictured);
    let left = picture.right() + 7.0;
    let color = if resp.hovered() { Color32::WHITE } else { LABEL };
    let underline = if resp.hovered() { Stroke::new(1.0, color) } else { Stroke::NONE };
    let format = egui::TextFormat { line_height: Some(19.0), underline, ..egui::TextFormat::simple(w::font(13.0), color) };
    let mut job = egui::text::LayoutJob::single_section(name.to_owned(), format);
    job.wrap = egui::text::TextWrapping { max_width: (rect.right() - 8.0 - left).max(20.0), max_rows: 2, ..Default::default() };
    let text = ui.painter().layout_job(job);
    ui.painter().galley(pos2(left, (rect.center().y - text.size().y / 2.0).round() - 1.0), text, color);
    s::focus(ui, &resp, resp.rect.expand(2.0), 2.0);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

/// Which Proton runs the game.
#[cfg(not(windows))]
fn compatibility(ui: &mut Ui, game: &Game) {
    s::group_title(ui, t!("Steam Play"));
    let Tools { choices, mut selected, native } = Tools::of(game.id, game.installed.as_ref(), game.owned.as_ref());
    let options: Vec<(Option<usize>, &str)> = choices.iter().enumerate().map(|(i, c)| (Some(i), c.1.as_str())).collect();
    let help = if selected.is_none() {
        t!("The saved compatibility choice is unavailable for this installation.")
    } else if native != Some(false) && client::proton_builds().is_empty() {
        t!("No installed Proton versions found.")
    } else {
        ""
    };
    if s::setting(ui, t!("Select compatibility tool"), help, |ui| s::choose(ui, &mut selected, &options)) {
        client::set_app_proton(game.id, selected.and_then(|i| choices[i].0.clone()));
    }
    if let Some(folder) = game.installed.as_ref().and_then(|g| local::compat::prefix_dir(&g.install_dir, game.id))
        && s::setting(ui, t!("Proton prefix"), &folder.display().to_string(), |ui| s::card_button(ui, t!("Browse…|steam")).clicked())
    {
        local::open_folder(&folder);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Event, PointerButton, RawInput};

    pub(super) const APP: AppId = 7;
    const PACK: AppId = 71;
    const EXTRA: AppId = 72;
    /// Another game with the same pages.
    const OTHER: AppId = 8;

    /// The window of a game, as it paints in a viewport of its own.
    pub(super) struct Bench {
        pub(super) egui: egui::Context,
        theme: Theme,
        pub(super) state: client::State,
        pub(super) local: local::LocalState,
        pub(super) library: Library,
        pub(super) size: Vec2,
        time: f64,
        pub(super) sent: Vec<Command>,
        pub(super) went: Vec<String>,
        pub(super) shapes: Vec<egui::epaint::ClippedShape>,
        /// Escape has closed it.
        pub(super) left: bool,
        /// A library folder with files, which goes with the bench.
        folder: Option<std::path::PathBuf>,
    }

    impl Drop for Bench {
        fn drop(&mut self) {
            if let Some(folder) = &self.folder {
                let _ = std::fs::remove_dir_all(folder);
            }
        }
    }

    impl Bench {
        pub(super) fn new(tab: PropTab) -> Self {
            let egui = egui::Context::default();
            egui_extras::install_image_loaders(&egui);
            ui::install_fonts(&egui);
            let theme = Theme { widget_style: ui::WidgetStyle::Steam, ..Theme::nevko() };
            theme.apply(&egui);
            let depot = |dlc_app, size| model::DepotInfo { dlc_app, manifests: vec![("public".into(), 1, size)], ..Default::default() };
            let branch = |name: &str, password| model::Branch { name: name.into(), description: "About it".into(), updated: 86_400, password, ..Default::default() };
            let game = OwnedApp {
                app_id: APP,
                name: "Game".into(),
                kind: "game".into(),
                branches: vec![branch("public", false), branch("beta", false), branch("secret", true)],
                depots: vec![depot(None, 9), depot(Some(PACK), 5 << 20)],
                cloud: Some(model::CloudConfig { quota: 100 << 20, ..Default::default() }),
                ..Default::default()
            };
            let dlc = |app_id, name: &str, acquired_at| OwnedApp { app_id, name: name.into(), kind: "dlc".into(), parent: Some(APP), acquired_at: Some(acquired_at), ..Default::default() };
            let apps = [game, dlc(PACK, "Pack", 86_400), dlc(EXTRA, "Extra", 3 * 86_400)];
            let state = client::State { apps: Some(apps.into_iter().map(|a| (a.app_id, a)).collect()), link: client::Link::Online, private_apps: Some(Default::default()), ..Default::default() };
            let installed = InstalledGame {
                app_id: APP,
                name: "Game".into(),
                install_dir: "/no/such/games/Game".into(),
                library: "/no/such/games".into(),
                size_on_disk: 3 << 30,
                last_updated: None,
                last_update_bytes: None,
                last_played: None,
                playtime_minutes: None,
                state: model::InstallState::Installed,
            };
            let flags = crate::builtin::settings::SharedFlags::default();
            {
                let mut flags = flags.lock().unwrap();
                (flags.cloud, flags.overlay_enabled, flags.auto_updates) = (true, true, true);
            }
            let library = Library { props: Some(Props { app: APP, tab, ..Default::default() }), flags: Some(flags), ..Default::default() };
            let local = local::LocalState { games: vec![installed], ..Default::default() };
            let mut bench = Self { egui, theme, state, local, library, size: Vec2::from(SIZE), time: 0.0, sent: Vec::new(), went: Vec::new(), shapes: Vec::new(), left: false, folder: None };
            bench.settle();
            bench.sent.clear();
            bench
        }

        /// Another page slides in.
        pub(super) fn settle(&mut self) {
            for _ in 0..6 {
                self.frame(vec![]);
            }
        }

        pub(super) fn frame(&mut self, events: Vec<Event>) {
            self.time += 0.1;
            let input = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, self.size)), time: Some(self.time), events, ..Default::default() };
            let (sender, mut sent) = tokio::sync::mpsc::unbounded_channel();
            let client = client::Client::from_sender(sender);
            let (mut registry, mut actions) = (extensions::Registry::default(), Vec::new());
            let app = self.library.props.as_ref().map_or(APP, |p| p.app);
            let custom = self.library.custom_index(app);
            let game = Game {
                id: app,
                name: self.state.app_name(app).unwrap_or("Game").into(),
                installed: self.local.games.iter().find(|g| g.app_id == app).cloned(),
                owned: self.state.apps.as_ref().and_then(|a| a.get(&app)).cloned(),
                custom,
            };
            let Self { library, theme, state, local, left, .. } = self;
            let mut out = self.egui.clone().run_ui(input, |ui| {
                let mut ctx = Ctx::new(state, local, theme, 1.0, &client, &mut registry, &mut actions);
                *left |= library.steam_property_pages(ui, theme, &mut ctx, &game);
            });
            out.textures_delta.clear();
            self.shapes = out.shapes;
            self.sent.extend(std::iter::from_fn(|| sent.try_recv().ok()));
            self.went.extend(actions.into_iter().filter_map(|a| if let Action::Navigate { page, arg } = a { Some(format!("{page} {}", arg.unwrap_or_default())) } else { None }));
        }

        pub(super) fn click(&mut self, at: Pos2) {
            let press = |pressed| Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Default::default() };
            for events in [vec![Event::PointerMoved(at)], vec![], vec![press(true)], vec![press(false)], vec![], vec![]] {
                self.frame(events);
            }
        }

        pub(super) fn type_in(&mut self, at: Pos2, text: &str) {
            self.click(at);
            self.frame(vec![Event::Text(text.into())]);
        }

        pub(super) fn key(&mut self, key: egui::Key, modifiers: egui::Modifiers) {
            let event = |pressed| Event::Key { key, physical_key: None, pressed, repeat: false, modifiers };
            self.frame(vec![event(true)]);
            self.frame(vec![event(false)]);
        }

        pub(super) fn escape(&mut self) {
            self.key(egui::Key::Escape, Default::default());
        }

        /// The properties of a game are asked for, as from its menu.
        fn open(&mut self, app: AppId, tab: PropTab) {
            self.library.props = Some(Props { app, tab, ..Default::default() });
            self.settle();
        }

        pub(super) fn game(&mut self) -> &mut OwnedApp {
            self.state.apps.as_mut().unwrap().get_mut(&APP).unwrap()
        }

        /// [`OTHER`] beside the game.
        fn with_another(mut self) -> Self {
            let (game, installed) = (self.game().clone(), self.local.games[0].clone());
            self.state.apps.as_mut().unwrap().insert(OTHER, OwnedApp { app_id: OTHER, name: "Other".into(), ..game });
            self.local.games.push(InstalledGame { app_id: OTHER, name: "Other".into(), ..installed });
            self
        }

        /// The game in a library folder where `file` of `steamapps` says `text`.
        pub(super) fn with_file(mut self, name: &str, file: &str, text: &str) -> Self {
            // Two tests may use the same name at the same time, and each removes its folder at the end.
            static FOLDERS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
            let number = FOLDERS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let folder = std::env::temp_dir().join(format!("aurora-props-{name}-{}-{number}", std::process::id()));
            let path = folder.join("steamapps").join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
            self.local.games[0].library = folder.clone();
            self.folder = Some(folder);
            self.settle();
            self
        }

        /// The field with the launch options.
        fn args(&self) -> Pos2 {
            self.text("If you know your way around, you can edit the launch options here.").center_bottom() + vec2(0.0, 30.0)
        }

        pub(super) fn has(&self, text: &str) -> bool {
            window::texts(&self.shapes).iter().any(|t| t.0 == text)
        }

        /// Where a text stands. The one of the page, when the list has it too.
        pub(super) fn text(&self, text: &str) -> Rect {
            let texts = window::texts(&self.shapes);
            texts.iter().rfind(|t| t.0 == text).unwrap_or_else(|| panic!("no {text:?} in {:?}", texts.iter().map(|t| &t.0).collect::<Vec<_>>())).1
        }

        /// The top and the height of the cards of the page.
        fn cards(&self) -> Vec<(f32, f32)> {
            self.shapes.iter().filter_map(|s| if let egui::Shape::Rect(r) = &s.shape { Some(r) } else { None }).filter(|r| r.fill == s::CARD && r.rect.width() > 500.0).map(|r| (r.rect.top(), r.rect.height())).collect()
        }

        fn now(&self) -> GameSettings {
            self.library.steam_choices(APP)
        }
    }

    #[test]
    fn the_list_has_the_pages_that_the_game_needs() {
        let bench = Bench::new(PropTab::General);
        let names = ["General", "Updates", "Installed Files", "Game Versions & Betas", "Controller", "DLC", "Game Recording", "Privacy", "Customization"];
        let ys: Vec<f32> = names.iter().map(|n| window::texts(&bench.shapes).iter().find(|t| t.0 == *n).unwrap_or_else(|| panic!("no {n}")).1.center().y).collect();
        assert!(ys.is_sorted(), "in the order of Steam: {ys:?}");
        assert!(!bench.has("Workshop"));
        // Not here, and Steam says nothing of it but its name.
        let mut bench = Bench::new(PropTab::Files);
        bench.local.games.clear();
        *bench.state.apps.as_mut().unwrap() = [(APP, OwnedApp { app_id: APP, name: "Game".into(), categories: vec![30], ..Default::default() })].into();
        bench.settle();
        assert!(["Installed Files", "Game Versions & Betas", "DLC"].iter().all(|n| !bench.has(n)));
        assert!(bench.has("Workshop") && bench.has("Launch Options"), "the first page is there in place of one that is not");
    }

    #[test]
    fn the_cards_have_the_places_of_steam() {
        // Read off pictures of a window of 842 points: two switches, and the lists for updates.
        assert_eq!(Bench::new(PropTab::General).cards()[0], (78.0, 46.0));
        assert_eq!(Bench::new(PropTab::Updates).cards()[..1], [(78.0, 98.0)]);
        assert_eq!(Bench::new(PropTab::Updates).cards()[1].0, 204.0);
        let files = Bench::new(PropTab::Files).cards();
        assert_eq!((files[0].0, files[1].1), (137.0, 62.0));
        let versions = Bench::new(PropTab::Betas);
        assert_eq!(versions.cards()[0].0, 78.0);
    }

    /// The page about the workshop, for a game with an item and a very long name.
    fn long_workshop() -> Bench {
        let mut bench = Bench::new(PropTab::Workshop);
        let name = "A Game with a Name That Is Very Long: The Definitive Collection of All Its Parts, Extended and Remastered Edition";
        (bench.game().name, bench.game().categories) = (name.into(), vec![30]);
        let item = r#""AppWorkshop" { "WorkshopItemsInstalled" { "1001" { "size" "5" "timeupdated" "99" } } }"#;
        bench.with_file("workshop", "workshop/appworkshop_7.acf", item)
    }

    #[test]
    fn the_buttons_of_the_workshop_stay_on_the_page() {
        let mut bench = long_workshop();
        let more = bench.text("Show Advanced Options");
        assert!(more.right() + 14.0 <= 816.0, "{more:?}");
        // A short name leaves both in one row.
        bench.game().name = "Game".into();
        bench.settle();
        assert!((bench.text("Visit the Game Workshop").center().y - bench.text("Show Advanced Options").center().y).abs() < 3.0);
    }

    #[test]
    fn no_text_leaves_its_page_or_lies_over_another() {
        for tab in TABS.iter().map(|t| t.0) {
            let bench = match tab {
                PropTab::Workshop => long_workshop(),
                _ => Bench::new(tab),
            };
            // Titles of columns and names are cut by their row, the rest has to fit.
            let texts: Vec<(String, Rect)> = window::texts(&bench.shapes).into_iter().filter(|t| t.1.left() > 196.0 && !t.0.trim().is_empty()).collect();
            for (i, (text, rect)) in texts.iter().enumerate() {
                assert!(rect.right() <= 830.0, "{tab:?}: {text:?} ends at {}", rect.right());
                for (other, place) in &texts[..i] {
                    assert!(!rect.shrink(1.5).intersects(place.shrink(1.5)), "{tab:?}: {text:?} over {other:?}");
                }
            }
        }
    }

    #[test]
    fn a_choice_reaches_the_downloads_at_once() {
        let mut bench = Bench::new(PropTab::Betas);
        assert!(!bench.has("secret"), "Aurora cannot unlock it");
        let beta = bench.text("beta").center();
        bench.click(beta);
        assert_eq!(bench.now().branch, "beta");
        assert!(matches!(&bench.sent[..], [Command::Install(r)] if r.branch == "beta" && r.app_id == APP));
        // Back again before anything was fetched there is nothing to do.
        bench.sent.clear();
        bench.click(bench.text("Default Public Version").center());
        assert_eq!((bench.now().branch.as_str(), bench.sent.len()), ("public", 0));
        // While the game runs its files stay as they are.
        bench.state.playing = Some(APP);
        bench.click(beta);
        assert_eq!((bench.now().branch.as_str(), bench.sent.len()), ("public", 0));
    }

    #[test]
    fn a_game_stays_on_the_beta_that_steam_installed() {
        let manifest = |beta: &str| format!(r#""AppState" {{ "appid" "7" "buildid" "5" "UserConfig" {{ "BetaKey" "{beta}" }} }}"#);
        let tick = |beta: &str| {
            let mut bench = Bench::new(PropTab::Dlc).with_file(beta, "appmanifest_7.acf", &manifest(beta));
            bench.click(pos2(bench.text("INSTALL").center().x + 6.0, bench.text("Pack").center().y));
            assert!(bench.now().branch.is_empty(), "nothing was chosen here");
            match &bench.sent[..] {
                [Command::Install(r)] => r.branch.clone(),
                other => panic!("{other:?}"),
            }
        };
        assert_eq!(tick("beta"), "beta");
        assert_eq!(tick("gone"), "public", "Steam took it away");

        // One that needs a code can't be fetched, so the player is asked.
        let mut bench = Bench::new(PropTab::Dlc).with_file("secret", "appmanifest_7.acf", &manifest("secret"));
        bench.click(pos2(bench.text("INSTALL").center().x + 6.0, bench.text("Pack").center().y));
        assert!(bench.sent.is_empty() && bench.library.launch_dialog_pending());
        assert!(bench.now().enabled_dlc.contains(&PACK));
        bench.library.keep_private();
        assert!(bench.now().enabled_dlc.is_empty(), "the tick goes back, as nothing is fetched");
        bench.library.set_game_branch(APP, "public".into(), "beta");
        bench.open(APP, PropTab::Betas);
        assert!(bench.has("secret"), "the page shows the version that the game is on");
        assert!(bench.has(crate::builtin::library::private::why()));
    }

    /// The session puts the new choice in the place of the old one.
    #[test]
    fn a_choice_does_not_cancel_the_download_of_its_game() {
        let mut bench = Bench::new(PropTab::Dlc);
        let running = model::DownloadStatus { app_id: APP, phase: model::DownloadPhase::Downloading, downloaded: 49, download_total: 50, ..Default::default() };
        bench.state.downloads.insert(APP, running);
        bench.settle();
        bench.click(pos2(bench.text("INSTALL").center().x + 6.0, bench.text("Pack").center().y));
        assert!(matches!(&bench.sent[..], [Command::Install(r)] if r.add_dlc == [PACK]), "{:?}", bench.sent);
    }

    #[test]
    fn nothing_goes_on_from_the_game_before() {
        let mut bench = Bench::new(PropTab::General).with_another();
        // The history of a field takes a text that has not changed for a moment.
        let wait = |bench: &mut Bench| (0..15).for_each(|_| bench.frame(vec![]));
        let undo = |bench: &mut Bench| bench.key(egui::Key::Z, egui::Modifiers::COMMAND);
        bench.type_in(bench.args(), "-novid");
        wait(&mut bench);
        undo(&mut bench);
        assert_eq!(bench.now().args, "", "Ctrl+Z works in one window");
        bench.type_in(bench.args(), "-secret");
        wait(&mut bench);
        bench.open(OTHER, PropTab::General);
        bench.click(bench.args());
        undo(&mut bench);
        assert_eq!((bench.library.steam_choices(OTHER).args.as_str(), bench.now().args.as_str()), ("", "-secret"));

        // A question about the saves of one game.
        bench.library.props.as_mut().unwrap().steam.delete_saves = Some((vec!["one.sav".into()], "one.sav".into()));
        bench.settle();
        assert!(bench.has("Delete one.sav from Steam Cloud?"));
        bench.open(APP, PropTab::General);
        assert!(!bench.has("Delete one.sav from Steam Cloud?"));
        bench.escape();
        assert!(bench.left);

        // How far the page was scrolled.
        bench.open(APP, PropTab::Customization);
        let top = bench.text("Artwork").top();
        let wheel = Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: vec2(0.0, -300.0), phase: egui::TouchPhase::Move, source: egui::MouseWheelSource::Trackpad, modifiers: Default::default() };
        bench.frame(vec![Event::PointerMoved(pos2(500.0, 300.0))]);
        bench.frame(vec![wheel]);
        bench.settle();
        assert!(bench.text("Artwork").top() < top - 100.0);
        bench.open(OTHER, PropTab::Customization);
        assert_eq!(bench.text("Artwork").top(), top);
    }

    #[test]
    fn a_move_or_a_backup_can_be_followed_and_called_off() {
        let progress = client::state::TransferProgress { done_bytes: 1, total_bytes: 4, to: None };
        let mut bench = Bench::new(PropTab::Files);
        bench.state.moving.insert(APP, client::state::TransferProgress { to: Some("/srv/games".into()), ..progress.clone() });
        bench.settle();
        assert!(bench.has("Moving content for “Game”…"));
        bench.click(bench.text("Backup game files").center());
        assert!(!bench.has("Cancel"), "one after the other");
        bench.click(bench.text("Move install folder").center());
        bench.click(bench.text("Cancel").center());
        assert!(matches!(bench.sent[..], [Command::CancelMove { app_id: APP }]), "{:?}", bench.sent);

        let mut bench = Bench::new(PropTab::Files);
        bench.state.backing_up.insert(APP, progress);
        bench.settle();
        assert!(bench.has("Backing up game files… 25%"));
        bench.click(bench.text("Backup game files").center());
        assert!(bench.has("Cancel"));
        // Another dialog knew where to, so this one does not guess how it went.
        bench.state.backing_up.clear();
        bench.settle();
        assert!(!bench.has("Failed") && !bench.has("Cancel") && bench.sent.is_empty());
    }

    #[test]
    fn english_is_there_when_all_languages_share_its_files() {
        let mut bench = Bench::new(PropTab::General);
        let french = model::DepotInfo { language: "french".into(), manifests: vec![("public".into(), 1, 5)], ..Default::default() };
        bench.game().depots.push(french);
        bench.settle();
        assert!(!bench.has("Language"), "one language is no choice");
        bench.game().languages = vec!["english".into(), "french".into()];
        bench.settle();
        bench.click(bench.text("Same as Aurora").center());
        assert!(bench.has("French"));
        bench.click(bench.text("English").center());
        assert!(matches!(&bench.sent[..], [Command::Install(r)] if r.language == "english" && r.language_chosen), "{:?}", bench.sent);
    }

    #[test]
    fn a_game_that_is_not_here_has_no_rule_for_updates() {
        let mut bench = Bench::new(PropTab::Updates);
        assert!(bench.has("Automatic Updates") && bench.has("Background Downloads"));
        bench.local.games.clear();
        bench.settle();
        assert!(!bench.has("Automatic Updates") && bench.has("Background Downloads"));
        assert_eq!(bench.cards()[0].0, 78.0);
    }

    #[test]
    fn dlc_is_sorted_by_a_click_and_ticked_in_its_row() {
        let mut bench = Bench::new(PropTab::Dlc);
        let order = |bench: &Bench| bench.text("Pack").top() < bench.text("Extra").top();
        assert!(!order(&bench), "the newest first");
        bench.click(bench.text("ADDED").center());
        assert!(order(&bench));
        bench.click(bench.text("NAME").center());
        assert!(!order(&bench));
        let tick = |bench: &Bench, name: &str| pos2(bench.text("INSTALL").center().x + 6.0, bench.text(name).center().y);
        // Something with files is fetched, or removed, at once.
        bench.click(tick(&bench, "Pack"));
        assert_eq!(bench.now().enabled_dlc, [PACK].into());
        assert!(matches!(&bench.sent[..], [Command::Install(r)] if r.add_dlc == [PACK]));
        bench.sent.clear();
        bench.click(tick(&bench, "Extra"));
        assert_eq!((bench.now().disabled_dlc, bench.sent.len()), ([EXTRA].into(), 0));
        bench.click(bench.text("Extra").center());
        assert_eq!(bench.went, [format!("store app:{EXTRA}")]);
        assert!(bench.library.wants_main_window());
    }

    #[test]
    fn recording_with_steam_is_a_launch_through_steam() {
        let mut bench = Bench::new(PropTab::Recording);
        bench.click(bench.text("View Recordings").center());
        assert_eq!(bench.went, [format!("screenshots {APP}/recording")]);
        let switch = pos2(bench.size.x - 24.0 - 12.0 - 19.0, bench.text("Record with Steam").center().y + 8.0);
        use client::LaunchRoute::{Auto, OfficialSteam, WindowlessHost};
        let anyway = "This game starts through the official Steam client in any case, so Steam can record it.";
        // The folder of this game can't be looked through for anti-cheat, so it goes to Steam by itself.
        // The switch is on then, and nothing can be changed.
        for _ in 0..500 {
            bench.settle();
            if bench.has(anyway) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(bench.has(anyway));
        bench.click(switch);
        assert_eq!(bench.now().launch_route, Auto);
        // Off again, a game starts as it did before.
        bench.local.games.clear();
        bench.settle();
        assert!(!bench.has(anyway));
        for before in [Auto, WindowlessHost] {
            bench.library.set_game_launch_route(APP, before);
            for route in [OfficialSteam, before] {
                bench.click(switch);
                assert_eq!(bench.now().launch_route, route);
            }
        }
        client::set_app_launch_route(APP, Auto);
    }

    #[test]
    fn a_dlc_can_be_private_on_its_own() {
        let mut bench = Bench::new(PropTab::Privacy);
        assert!(!bench.has("Pack"), "folded while all are like the game");
        bench.state.private_apps = Some([PACK].into());
        bench.library.props.as_mut().unwrap().steam.private_dlc = None;
        bench.size.y = 900.0;
        bench.frame(vec![]);
        bench.frame(vec![]);
        assert!(bench.has("You chose which DLC of this game is private."));
        let at = pos2(196.0 + 24.0 + 12.0 + 31.0, bench.text("Extra").center().y);
        bench.click(at);
        assert!(matches!(&bench.sent[..], [Command::SetAppsPrivate { app_ids, private: true }] if *app_ids == [EXTRA]), "{:?}", bench.sent.len());
        // Without Steam's list there is nothing to change.
        bench.state.private_apps = None;
        bench.frame(vec![]);
        assert!(!bench.has("Pack"));
    }

    #[test]
    fn a_full_cloud_is_told_under_its_switch() {
        let mut bench = Bench::new(PropTab::General);
        let report = model::CloudReport { app_id: APP, cloud_files: 20, max_files: 20, left_out: vec!["%Saves%dir/one.sav".into()], ..Default::default() };
        bench.state.cloud.insert(APP, report);
        bench.size.y = 1200.0;
        bench.frame(vec![]);
        bench.frame(vec![]);
        let words = "Steam Cloud is full for this game: 20 of 20 files. Only on this PC (1): one.sav";
        let below = bench.text(words).top() - bench.text("100 MB available").bottom();
        assert!((0.0..40.0).contains(&below), "{below}");
    }

    #[test]
    fn a_save_leaves_the_cloud_after_a_question() {
        let mut bench = Bench::new(PropTab::General);
        let file = |name: &str| model::CloudFile { raw: format!("%Saves%{name}"), name: name.into(), size: 2048, time: 1 };
        let report = model::CloudReport { app_id: APP, cloud_bytes: 4096, cloud_files: 2, files: vec![file("one.sav"), file("two.sav")], ..Default::default() };
        bench.state.cloud.insert(APP, report);
        bench.size.y = 1200.0;
        bench.frame(vec![]);
        bench.frame(vec![]);
        assert!(bench.has("100 MB available") && bench.has("4 KB stored / "));
        bench.click(bench.text("Show").center());
        // The cross at the end of its line.
        bench.click(pos2(842.0 - 26.0 - 12.0 - 9.0, bench.text("two.sav").center().y));
        assert!(bench.has("Delete two.sav from Steam Cloud?") && bench.sent.is_empty());
        bench.escape();
        assert!(!bench.left && !bench.has("Delete two.sav from Steam Cloud?"), "Escape is the answer to the question");
        bench.click(pos2(842.0 - 26.0 - 12.0 - 9.0, bench.text("one.sav").center().y));
        bench.click(bench.text("Delete").center());
        assert!(matches!(&bench.sent[..], [Command::CloudDelete { app_id: APP, names, .. }] if names == &["%Saves%one.sav"]));
    }

    #[test]
    fn escape_leaves_the_field_first() {
        let mut bench = Bench::new(PropTab::General);
        bench.type_in(bench.args(), "-novid");
        assert_eq!(bench.now().args, "-novid");
        bench.escape();
        assert!(!bench.left);
        bench.escape();
        assert!(bench.left);
    }

    #[test]
    fn a_non_steam_game_has_its_program_and_folder() {
        let id = super::super::super::CUSTOM_ID_BIT | 1;
        let mut bench = Bench::new(PropTab::General);
        bench.library.custom = vec![super::super::super::CustomGame { name: "Tool".into(), exe: "/opt/tool/run.sh".into(), id, ..Default::default() }];
        bench.library.props.as_mut().unwrap().app = id;
        bench.settle();
        assert!(["Shortcut", "Customization", "TARGET", "START IN", "LAUNCH OPTIONS"].iter().all(|t| bench.has(t)));
        assert!(!bench.has("Updates") && !bench.has("Compatibility"), "it is no Windows program");
        assert_eq!(bench.text("TARGET").left().round(), 220.0);
        assert!(bench.has("/opt/tool"), "where it starts without a folder");
        let field = bench.text("START IN").center_bottom() + vec2(0.0, 25.0);
        bench.type_in(field, "/srv");
        assert_eq!(bench.library.custom[0].start_dir, "/srv");
        // A name that is emptied stays until there is another one.
        assert_eq!(bench.library.custom[0].name, "Tool");
    }
}
