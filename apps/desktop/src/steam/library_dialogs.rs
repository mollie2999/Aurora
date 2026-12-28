//! The dialogs of the library.

use super::game::enter;
use super::*;
use crate::builtin::storage_ui::{Folder, Folders, YELLOW};
use crate::steam::{glyphs as g, settings_window};
use egui::{Pos2, Role, Vec2, WidgetInfo};
use local::programs::Program;
use ui::steam_style::{self as s, Look, hex};

const SQUARE: CornerRadius = CornerRadius::ZERO;
const SOFT: Color32 = hex(0xb8bcbf);
/// Text of the older dialogs.
const PALE: Color32 = hex(0xacb2b8);
/// The window for a program, as Steam opens it. Steam lets it shrink to 600 x 400.
const PROGRAMS: [f32; 2] = [700.0, 650.0];
/// The letters that Steam's field for the name of a collection takes.
pub(super) const LONGEST_NAME: usize = 32;

/// Whether one of Steam's own lists has this name. Steam refuses it for a collection.
pub(super) fn is_steams_own(name: &str) -> bool {
    let lists = [t!("Favorites|steam"), t!("Uncategorized|steam"), t!("Hidden|steam"), t!("All"), t!("Recent"), t!("Ready to play|steam"), t!("Remote Play Optimized"), "EA Play"];
    lists.into_iter().any(|list| model::cmp_ignore_case(list, name.trim()).is_eq())
}

/// What these views remember between frames.
#[derive(Default)]
pub(super) struct State {
    folders: Folders,
    programs: Option<Programs>,
    /// The save that is kept: the one of the cloud, or the one of this PC.
    keep_cloud: Option<bool>,
}

/// The programs that can be added, while their window is open.
struct Programs {
    list: Vec<Offer>,
    search: String,
    by_place: bool,
    descending: bool,
}

struct Offer {
    program: Program,
    /// The address of its picture.
    icon: Option<String>,
    /// Steam's own id, when the official client has it as a shortcut.
    steam_app_id: Option<u32>,
    /// The folder it starts in there.
    start_dir: String,
    ticked: bool,
}

/// The cross at the corner of a dialog; Escape counts too.
fn cross(ui: &mut Ui) -> bool {
    s::close_cross(ui, ui.max_rect().right_top() + vec2(24.0, -24.0))
}

/// Bold capitals of 12 points.
fn caps(p: &egui::Painter, text: &str, color: Color32, width: f32) -> Arc<egui::Galley> {
    let format = egui::TextFormat { extra_letter_spacing: 0.5, ..egui::TextFormat::simple(w::font_bold(12.0), color) };
    s::cut_job(p, egui::text::LayoutJob::single_section(text.to_uppercase(), format), width)
}

/// Something to click on, with its name for screen readers.
fn spot(ui: &Ui, id: impl egui::AsIdSalt, rect: Rect, role: Role, name: &str) -> egui::Response {
    let resp = ui.interact(rect, ui.scope_id().with(id), Sense::click());
    resp.widget_info(|| WidgetInfo::labeled(role, true, name));
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// A folder to install to. True when it was clicked.
fn folder_row(ui: &mut Ui, folder: &Folder, on: bool, fits: bool) -> bool {
    ui.add_space(4.0);
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 46.0), Sense::hover());
    ui.add_space(4.0);
    let resp = spot(ui, ("folder", &folder.path), rect, Role::RadioButton, &folder.name);
    let fill = if on { s::BLUE } else if resp.hovered() { s::TEXT_DEAD } else { s::MENU };
    ui.painter().rect_filled(rect, 2.0, fill);
    let y = rect.center().y;
    let color = if on || resp.hovered() { Color32::WHITE } else { s::TEXT };
    let glyph = Rect::from_center_size(pos2(rect.left() + 24.0, y), Vec2::splat(16.0));
    g::paint(ui, glyph, if fits { g::DRIVE } else { g::ALERT }, if fits { color } else { YELLOW });
    let p = ui.painter();
    let free = caps(p, &t!("{size} free", size = ui::bytes_short(folder.free, 2)), color, 200.0);
    let end = s::galley(p, pos2(rect.right() - 16.0, y), Align::Max, free, color).left();
    let room = end - rect.left() - 44.0 - 12.0 - if folder.usual { 28.0 } else { 0.0 };
    let name = folder.shown(p, egui::TextFormat::simple(w::font(16.0), color), room);
    let name = s::galley(p, pos2(rect.left() + 44.0, y), Align::Min, name, color);
    if folder.usual {
        g::paint(ui, Rect::from_center_size(pos2(name.right() + 16.0, y - 1.0), Vec2::splat(16.0)), g::STAR, if on { Color32::WHITE } else { YELLOW });
    }
    s::focus(ui, &resp, rect, 2.0);
    resp.on_hover_text(folder.path.display().to_string()).clicked()
}

/// "Save as Dynamic Collection" with its glyph in the middle.
fn save_title(ui: &mut Ui) {
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 32.0), Sense::hover());
    let label = t!("Save as {icon}Dynamic Collection", icon = "\0");
    let (before, after) = label.split_once('\0').unwrap_or((&label, ""));
    let font = egui::FontId::new(22.0, ui::theme::bold());
    let end = s::line(ui.painter(), row.left_center(), Align::Min, before.trim_end(), font.clone(), Color32::WHITE).right() + 6.0;
    g::paint(ui, Rect::from_min_size(pos2(end, row.top()), Vec2::splat(32.0)), g::DYNAMIC, Color32::WHITE);
    s::line(ui.painter(), pos2(end + 36.0, row.center().y), Align::Min, after.trim_start(), font, Color32::WHITE);
}

/// The two gradients of a choice of [`Library::steam_naming_dialog`], paler
/// while there is no name. `mark`: the glyph of a dynamic collection before the label.
fn wide_button(ui: &Ui, rect: Rect, label: &str, mark: bool, enabled: bool) -> bool {
    let resp = ui.interact(rect, ui.scope_id().with(("create", mark)), if enabled { Sense::click() } else { Sense::hover() });
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, enabled, label));
    let k = ui.ctx().animate_bool_with_time(resp.id.with("over"), enabled && resp.hovered(), 0.2);
    let grey = |c: Color32| {
        // `saturate(.2)` of a style sheet.
        let light = 0.213 * c.r() as f32 + 0.715 * c.g() as f32 + 0.072 * c.b() as f32;
        let pale = |v: u8| (light + 0.2 * (v as f32 - light)) as u8;
        if enabled { c } else { Color32::from_rgb(pale(c.r()), pale(c.g()), pale(c.b())) }
    };
    s::sliding(ui.painter(), rect, grey(hex(0x47bfff)), grey(hex(0x1a44c2)), 0.25 * (1.0 - k), CornerRadius::same(2));
    let color = if enabled { hex(0xdfe3e6) } else { hex(0xc3cbd6) };
    let text = s::line(ui.painter(), rect.center() + vec2(if mark { 10.5 } else { 0.0 }, 0.0), Align::Center, &label.to_uppercase(), w::font(14.0), color);
    if mark {
        g::paint(ui, Rect::from_center_size(pos2(text.left() - 13.0, rect.center().y), Vec2::splat(16.0)), g::DYNAMIC, Color32::WHITE);
    }
    s::focus(ui, &resp, rect, 2.0);
    enabled && resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

impl Library {
    /// A new collection, or a new name for one.
    pub(crate) fn steam_naming_dialog(&mut self, ui: &mut Ui, _t: &Theme, ctx: &Ctx) -> bool {
        let Some(mut naming) = self.naming.take() else { return true };
        if naming.taken {
            let name = naming.name.trim().to_owned();
            let refused = is_steams_own(&name);
            let dynamic = naming.dynamic || naming.filter.is_some() || naming.index.and_then(|i| self.collections.get(i)).is_some_and(|c| c.dynamic.is_some());
            let modal = w::modal(ui.ctx(), egui::Id::unique("steam-collection-overwrite")).show(ui.ctx(), |ui| {
                ui.set_width(s::dialog_width(ui.ctx(), 500.0));
                ui.spacing_mut().item_spacing.y = 0.0;
                s::dialog_title(ui, if dynamic { t!("Save as Dynamic Collection") } else { t!("Save as Collection") }, !refused);
                if refused {
                    s::dialog_text(ui, &t!("The collection “{name}” can't be replaced. Use another name for this one.", name = name));
                    return s::dialog_buttons(ui, &[(t!("OK"), Look::Blue, true)]).map(|_| 1);
                }
                s::dialog_text(ui, &t!("Collection “{name}” already exists. Overwrite?", name = name));
                s::dialog_buttons(ui, &[(t!("OK"), Look::Red, true), (t!("Cancel"), Look::Grey, true)])
            });
            if modal.inner == Some(0) {
                while let Some(i) = self.collection_named(&name) {
                    self.delete_collection(i);
                }
                self.steam_made(naming);
            } else if modal.inner.is_none() && !modal.should_close() {
                self.naming = Some(naming);
            } else if naming.index.is_none() {
                // Back to the dialog as it was. One that is there already keeps its old name, as in Steam.
                self.naming = Some(Naming { taken: false, dynamic: false, ..naming });
            }
            return true;
        }

        let rename = naming.index.is_some();
        // The filters that are to be saved, if they were chosen before the name.
        let chosen: Option<Vec<filter::Choice>> = naming.filter.as_ref().and_then(filter::Rules::read).map(|rules| rules.sorted());
        let modal = w::modal(ui.ctx(), egui::Id::unique("steam-collection-name")).show(ui.ctx(), |ui| {
            ui.set_width(600.0f32.min(ui.ctx().content_rect().width() - 80.0));
            ui.spacing_mut().item_spacing.y = 0.0;
            if let Some(chosen) = &chosen {
                save_title(ui);
                s::gap(ui, 16.0);
                s::field_title(ui, t!("Selected Filters"));
                let room = Rect::from_min_size(ui.cursor().min + vec2(20.0, 8.0), vec2(ui.available_width() - 64.0, 30.0));
                let mut chips = filter::Chips::new(room);
                self.choice_chips(ui, ctx, &mut chips, chosen, false);
                ui.add_space(8.0 + chips.height() + 12.0);
            } else {
                s::dialog_title(ui, if rename { t!("Rename collection") } else { t!("New Collection|steam") }, false);
            }
            let (label, _) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::hover());
            let at = pos2(label.left(), label.top() + 10.5);
            let end = s::line(ui.painter(), at, Align::Min, &t!("Name of this collection").to_uppercase(), s::font_light(13.0), PALE).right();
            let name = &mut naming.name;
            let missing = name.trim().is_empty();
            let k = ui.ctx().animate_bool_with_time(label_id(ui), missing, 0.21);
            s::line(ui.painter(), pos2(end + 10.0, at.y), Align::Min, &t!("( REQUIRED )").to_uppercase(), w::font(13.0), hex(0xb96363).gamma_multiply(0.6 * k));
            // A longer name from elsewhere can only become shorter.
            let most = LONGEST_NAME.max(name.chars().count());
            let field = s::input(ui, name, "", ui.available_width(), false);
            if let Some((end, _)) = name.char_indices().nth(most) {
                name.truncate(end);
            }
            w::autofocus(&field, name.is_empty() || chosen.is_some());
            let entered = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) && !missing;
            if chosen.is_some() {
                for text in [
                    t!("Keeps this search as a collection. You can change its name and filters later, drag games in or out of it, or delete it."),
                    t!("Filters fill a dynamic collection. New games that match are added to it automatically."),
                ] {
                    ui.add_space(10.0);
                    s::dialog_text(ui, text);
                }
            }
            if rename || chosen.is_some() {
                let button = s::dialog_buttons(ui, &[(t!("Save"), Look::Blue, !missing), (t!("Cancel"), Look::Grey, true)]);
                return (button == Some(0) || entered, false, button == Some(1) || cross(ui));
            }
            ui.add_space(32.0);
            s::field_title(ui, t!("Select a collection type"));
            let choices = [
                (t!("Create Collection"), t!("You decide what goes into a collection: drag games onto it, or right-click a game and add it from the menu.")),
                (t!("Create Dynamic Collection"), t!("Filters fill a dynamic collection. New games that match are added to it automatically.")),
            ];
            let wide = (ui.available_width() - 24.0) / 2.0;
            let help = choices.map(|(_, text)| {
                let mut job = egui::text::LayoutJob::single_section(text.to_owned(), egui::TextFormat { line_height: Some(19.0), ..egui::TextFormat::simple(w::font(13.0), hex(0xa2acbb)) });
                job.wrap.max_width = wide - 16.0;
                ui.painter().layout_job(job)
            });
            let lines = help.iter().map(|h| h.size().y).fold(0.0, f32::max);
            let (tray, _) = ui.allocate_exact_size(vec2(ui.available_width(), 8.0 + 38.0 + lines + 16.0 + 8.0), Sense::hover());
            ui.painter().rect_filled(tray, 4.0, Color32::from_white_alpha(0x11));
            let grey = |rgb, alpha: u32| hex(rgb).gamma_multiply(alpha as f32 / 255.0);
            let mut made = [false; 2];
            for (i, ((label, _), help)) in choices.into_iter().zip(help).enumerate() {
                let inner = tray.shrink(8.0);
                let inner = Rect::from_min_size(inner.min + vec2((wide + 8.0) * i as f32, 0.0), vec2(wide, inner.height()));
                let button = Rect::from_min_size(inner.min + vec2(0.0, 2.0), vec2(wide, 34.0));
                let about = inner.with_min_y(button.bottom() + 2.0);
                w::gradient(ui.painter(), about, grey(0x555555, 0xa4), grey(0x5e5e5e, 0x66), false);
                ui.painter().galley(about.min + Vec2::splat(8.0), help, Color32::WHITE);
                made[i] = wide_button(ui, button, label, i == 1, !missing);
            }
            (made[0] || made[1] || entered, made[1], cross(ui))
        });
        let (done, dynamic, cancel) = modal.inner;
        if done {
            naming.dynamic = dynamic;
            naming.taken = is_steams_own(&naming.name) || !rename && self.collection_named(&naming.name).is_some();
            if naming.taken {
                self.naming = Some(naming);
            } else {
                self.steam_made(naming);
            }
        } else if !cancel && !modal.should_close() {
            self.naming = Some(naming);
        }
        true
    }

    /// The collection that has this name, in capitals or not.
    fn collection_named(&self, name: &str) -> Option<usize> {
        self.collections.iter().position(|c| model::cmp_ignore_case(c.name.trim(), name.trim()).is_eq())
    }

    /// The name is given. A new collection shows its page, as in Steam.
    fn steam_made(&mut self, mut naming: Naming) {
        let new = naming.index.is_none();
        if naming.dynamic {
            naming.filter = Some(filter::blank());
            self.steam.collections.editing = true;
        }
        self.naming = Some(naming);
        self.named();
        if new {
            self.exit_search();
            (self.selected, self.custom_selected) = (None, None);
            self.collections_view = Some(CollectionsView::Detail(self.collections.len() - 1));
        }
    }

    /// "Add Non-Steam Game", in a window of its own.
    pub(crate) fn steam_add_dialog(&mut self, ui: &mut Ui, _t: &Theme, ctx: &mut Ctx) -> bool {
        if self.adding.is_none() {
            self.steam.dialogs.programs = None;
            return true;
        }
        let mut programs = self.steam.dialogs.programs.take().unwrap_or_else(|| self.steam_programs(ctx));
        let mut done = None;
        let id = egui::ViewportId::from_hash_of("steam-add-program");
        let open = settings_window::window(ui.ctx(), id, t!("Add Non-Steam Game|steam"), PROGRAMS, |ui| {
            ui.painter().rect_filled(ui.max_rect(), SQUARE, s::DIALOG);
            ui.painter().add(corner_light(ui.max_rect()));
            let mut inner = ui.new_child(egui::UiBuilder::new().max_rect(ui.max_rect().shrink(24.0)));
            done = programs.show(&mut inner);
        });
        match done {
            Some(true) => self.steam_add_programs(ctx, programs),
            Some(false) => self.adding = None,
            None if !open => self.adding = None,
            None => self.steam.dialogs.programs = Some(programs),
        }
        true
    }

    /// The programs of this computer, and the shortcuts of the official client
    /// that are not here yet.
    fn steam_programs(&self, ctx: &Ctx) -> Programs {
        let shortcuts = self.steam_shortcuts(ctx).into_iter().filter(|(s, new)| *new && !s.hidden).map(|(s, _)| {
            let steam_app_id = (s.app_id != 0).then_some(s.app_id);
            let program = Program {
                name: s.display_name(),
                command: if s.launch_options.is_empty() { s.exe.clone() } else { format!("{} {}", s.exe, s.launch_options) },
                icon: Some(PathBuf::from(&s.icon)).filter(|i| i.is_file()),
                exe: s.exe.into(),
                args: s.launch_options,
            };
            Offer { steam_app_id, start_dir: s.start_dir, ..Offer::new(program) }
        });
        let mut list: Vec<Offer> = shortcuts.collect();
        for program in local::programs::all(i18n::language().code()) {
            if !list.iter().any(|o| o.program.exe == program.exe && o.program.args == program.args) {
                list.push(Offer::new(program));
            }
        }
        Programs { list, search: String::new(), by_place: false, descending: false }
    }

    /// Add what has a tick, and open the first one.
    fn steam_add_programs(&mut self, ctx: &mut Ctx, programs: Programs) {
        self.adding = None;
        let first = self.custom.len();
        let account = Some((ctx.state.steam_id & 0xFFFF_FFFF) as u32).filter(|a| *a != 0);
        let root = Some(&ctx.local.steam_root).filter(|r| !r.as_os_str().is_empty());
        for Offer { program, steam_app_id, start_dir, .. } in programs.list.into_iter().filter(|o| o.ticked) {
            let steam_app_id = steam_app_id.or_else(|| local::shortcuts::app_id_for_exe(root?, account, &program.exe));
            self.custom.push(CustomGame { name: program.name, exe: program.exe.display().to_string(), args: program.args, steam_app_id, start_dir, id: 0 });
        }
        self.give_custom_ids();
        let added = &self.custom[first..];
        let Some(one) = added.first() else { return };
        if added.len() == 1 {
            ctx.toast(t!("{name} was added to your library", name = one.name));
        }
        (self.selected, self.custom_selected) = (None, Some(first));
    }

    /// The non-Steam games of the official client: they are in the list of
    /// [`Library::steam_add_dialog`] with the other programs.
    pub(crate) fn steam_import_dialog(&mut self, _ui: &mut Ui, _t: &Theme, _ctx: &mut Ctx) -> bool {
        if self.importing.take().is_some() {
            self.adding = Some(CustomGame::default());
        }
        true
    }

    /// "Install".
    pub(crate) fn steam_install_dialog(&mut self, ui: &mut Ui, _t: &Theme, ctx: &mut Ctx) -> bool {
        let Some(dlg) = &mut self.install_dialog else { return true };
        let id = dlg.app;
        // Several games go through one dialog, as in Steam.
        let all: Vec<AppId> = std::iter::once(id).chain(dlg.also.iter().copied()).collect();
        let names: Vec<&str> = all.iter().map(|id| ctx.state.app_name(*id).unwrap_or_default()).collect();
        let name = side::listing(&names);
        let platforms: Vec<(String, bool)> = all.iter().map(|id| InstallDialog::unsearched(*id, ctx)).map(|d| (d.platform, d.choose_platform)).collect();
        dlg.choose_platform = platforms.iter().any(|p| p.1);
        // Folders that were added while this is open show up too.
        let mut folders = self.steam.dialogs.folders.get(ctx).to_vec();
        for path in dlg.libraries.iter().filter(|p| !ctx.local.libraries.contains(p)) {
            folders.push(Folder { path: path.clone(), name: path.display().to_string(), free: fs4_free(path).unwrap_or(0), total: 0, usual: false });
        }
        let size = dlg.size(ctx) + dlg.also.iter().map(|id| InstallDialog { platform: dlg.platform.clone(), ..InstallDialog::unsearched(*id, ctx) }.size(ctx)).sum::<u64>();
        let (found, egui) = (dlg.found.clone(), ui.ctx().clone());
        let fits = |folder: &Folder| size < folder.free + found.as_ref().map_or(0, |f| f.there(&egui, &folder.path));
        let room = folders.iter().find(|f| f.path == dlg.library).is_some_and(fits);
        let (mut manage, mut go, mut close, mut other_pc) = (false, false, false, false);
        let modal = w::modal(ui.ctx(), egui::Id::unique(("steam-install", id))).show(ui.ctx(), |ui| {
            // The size of the window that Steam opens for it.
            ui.set_width(492.0);
            ui.set_min_height(432.0);
            ui.spacing_mut().item_spacing.y = 0.0;
            let area = ui.max_rect();
            s::dialog_title(ui, t!("Install|steam"), false);
            ui.add_space(4.0);
            product(ui, id, &name, size);
            ui.add_space(12.0);
            s::check(ui, &mut dlg.desktop, t!("Create desktop shortcut|steam"));
            if dlg.choose_platform {
                ui.add_space(12.0);
                heading(ui, t!("Version"));
                let mut windows = dlg.platform == "windows";
                if s::segments(ui, &mut windows, &[(true, t!("Windows (runs with Proton)")), (false, t!("Linux (native)"))]) {
                    dlg.platform = if windows { "windows" } else { "linux" }.into();
                }
            }
            ui.add_space(16.0);
            let title = heading(ui, t!("Install to:"));
            let cog = Rect::from_min_size(pos2(title.right() - 30.0, title.top()), Vec2::splat(30.0));
            let resp = spot(ui, "storage", cog, Role::Button, t!("Manage Storage"));
            ui.painter().rect_filled(cog, 2.0, if resp.hovered() { hex(0x464d58) } else { s::MENU });
            g::paint(ui, cog.shrink(5.0), g::COG, Color32::WHITE);
            s::focus(ui, &resp, cog, 2.0);
            manage = s::tip_at(resp, t!("Manage Storage"), egui::RectAlign::LEFT).clicked();
            let rows = |ui: &mut Ui| {
                for folder in &folders {
                    if folder_row(ui, folder, folder.path == dlg.library, fits(folder)) {
                        dlg.library = folder.path.clone();
                    }
                }
            };
            // In a low window the list gets what the rest leaves: the line and the
            // block below it, the buttons, and 24 around the dialog.
            let below = 25.0 + if all.len() == 1 { 28.0 + 4.0 + 34.0 + 12.0 } else { 0.0 } + 48.0;
            let left = ui.ctx().content_rect().height() - 48.0 - (ui.cursor().top() - area.top()) - below;
            egui::ScrollArea::vertical().max_height(left.clamp(54.0, 4.0 * 54.0)).show(ui, rows);
            let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), 25.0), Sense::hover());
            if !room {
                let text = caps(ui.painter(), t!("Not enough space|steam"), YELLOW, line.width());
                let at = pos2(line.right() - 4.0, line.bottom() - 8.5);
                let text = s::galley(ui.painter(), at, Align::Max, text, YELLOW);
                g::paint(ui, Rect::from_center_size(pos2(text.left() - 14.0, at.y - 1.0), Vec2::splat(16.0)), g::ALERT, YELLOW);
            } else if found.as_ref().is_some_and(|f| f.library == dlg.library) {
                let text = s::cut(ui.painter(), t!("The folder of this game already has files here."), w::font(12.0), s::TEXT_DIM, line.width());
                s::galley(ui.painter(), pos2(line.left(), line.bottom() - 8.5), Align::Min, text, s::TEXT_DIM);
            }
            // Not in Steam's window, where a game comes from another PC by itself.
            if all.len() == 1 {
                other_pc = s::button_sized(ui, t!("Install from another PC (Steam)"), Look::Grey, 28.0, 13.0, 0.0).clicked();
                ui.add_space(4.0);
                ui.label(w::text(t!("Opens the official client, where the folder and version chosen here don't count. The other PC must run Steam on the same network."), 12.0, s::TEXT_DIM));
                ui.add_space(12.0);
            }
            // The buttons stand at the foot of the dialog.
            ui.add_space((area.top() + 432.0 - 48.0 - ui.cursor().top()).max(0.0));
            let main = if room { t!("Install|steam") } else { t!("Manage Storage") };
            match s::dialog_buttons(ui, &[(main, Look::Blue, true), (t!("Cancel"), Look::Grey, true)]) {
                Some(0) if room => go = true,
                Some(0) => manage = true,
                Some(_) => close = true,
                None => go = room && enter(ui),
            }
            close |= cross(ui);
        });
        if manage {
            ctx.navigate("settings", Some("storage".into()));
        }
        if other_pc {
            ctx.act(extensions::Action::HandOver(client::Errand::Install(id)));
            close = true;
        }
        if let Some(d) = self.install_dialog.as_ref().filter(|_| other_pc || go) {
            for id in &all {
                // One that was ticked for an install that never ended goes.
                self.shortcut_after_install.remove(id);
                if d.desktop {
                    self.shortcut_after_install.insert(*id, d.library.clone());
                }
            }
        }
        if go {
            let d = self.install_dialog.take().expect("open");
            for (id, (usual, choice)) in all.into_iter().zip(platforms) {
                self.queue_install_as(ctx, id, Some(d.library.clone()), if choice { d.platform.clone() } else { usual });
            }
            if d.now {
                ctx.send(Command::StartDownload { app_id: id });
            }
        } else if close || modal.should_close() {
            self.install_dialog = None;
        }
        true
    }

    /// "Uninstall".
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn steam_uninstall_dialog(&mut self, ui: &mut Ui, _t: &Theme, ctx: &mut Ctx, id: AppId, name: &str, installed: Option<&InstalledGame>) -> bool {
        if !matches!(self.dialog, Some(Dialog::Uninstall(app)) if app == id) {
            return true;
        }
        let Some(game) = installed.filter(|_| !self.uninstalling.contains_key(&id)) else {
            self.dialog = None;
            return true;
        };
        let wait = if ctx.state.playing == Some(id) {
            Some(t!("Close the game first."))
        } else {
            self.is_app_busy(ctx, id).then_some(t!("Wait for the file operation to finish first."))
        };
        let modal = w::modal(ui.ctx(), egui::Id::unique(("steam-uninstall", id))).show(ui.ctx(), |ui| {
            ui.set_width(600.0f32.min(ui.ctx().content_rect().width() - 80.0));
            ui.spacing_mut().item_spacing.y = 0.0;
            s::dialog_title(ui, t!("Uninstall|steam"), false);
            s::dialog_text(ui, &t!("Uninstall {name} from this device? You keep the game in your library. To play it here again, you have to download all of it once more.", name = name));
            ui.add_space(16.0);
            // Steam leaves files that it did not install. Aurora removes the whole folder.
            s::dialog_text(ui, t!("Saves kept inside the game folder are deleted too. Steam Cloud saves aren't affected."));
            if let Some(wait) = wait {
                ui.add_space(16.0);
                ui.label(egui::RichText::new(wait).font(w::font(14.0)).color(YELLOW));
            }
            ui.add_space(16.0);
            let button = s::dialog_buttons(ui, &[(t!("Uninstall|steam"), Look::Blue, wait.is_none()), (t!("Cancel"), Look::Grey, true)]);
            let button = button.or((wait.is_none() && enter(ui)).then_some(0));
            if cross(ui) { Some(1) } else { button }
        });
        if modal.inner == Some(0) {
            self.start_uninstall_bg(ctx, ui.ctx().clone(), game.clone(), name.to_owned());
        }
        if modal.inner.is_some() || modal.should_close() {
            self.dialog = None;
        }
        true
    }

    /// "Uninstall" for the games that were picked in the column.
    pub(super) fn steam_uninstall_several(&mut self, ui: &Ui, ctx: &mut Ctx) {
        let asked = &self.steam.side.uninstalling;
        let games: Vec<InstalledGame> = ctx.local.games.iter().filter(|g| asked.contains(&g.app_id) && !self.uninstalling.contains_key(&g.app_id)).cloned().collect();
        if games.is_empty() {
            return self.steam.side.uninstalling.clear();
        }
        let wait = games.iter().find_map(|g| match g.app_id {
            id if ctx.state.playing == Some(id) => Some(t!("Close the game first.")),
            id => self.is_app_busy(ctx, id).then_some(t!("Wait for the file operation to finish first.")),
        });
        let names: Vec<String> = games.iter().map(|g| ctx.state.app_name(g.app_id).unwrap_or(&g.name).to_owned()).collect();
        let modal = w::modal(ui.ctx(), egui::Id::unique("steam-uninstall-several")).show(ui.ctx(), |ui| {
            ui.set_width(600.0f32.min(ui.ctx().content_rect().width() - 80.0));
            ui.spacing_mut().item_spacing.y = 0.0;
            s::dialog_title(ui, t!("Uninstall|steam"), false);
            s::dialog_text(ui, t!("Uninstall the selected titles from this device? You keep them in your library. To play them again, you have to download all their files once more."));
            ui.add_space(16.0);
            // Steam does not name them.
            egui::ScrollArea::vertical().max_height(200.0).show(ui, |ui| s::dialog_text(ui, &names.join("\n")));
            ui.add_space(16.0);
            s::dialog_text(ui, t!("Saves kept inside the game folder are deleted too. Steam Cloud saves aren't affected."));
            if let Some(wait) = wait {
                ui.add_space(16.0);
                ui.label(egui::RichText::new(wait).font(w::font(14.0)).color(YELLOW));
            }
            ui.add_space(16.0);
            let button = s::dialog_buttons(ui, &[(t!("Uninstall|steam"), Look::Blue, wait.is_none()), (t!("Cancel"), Look::Grey, true)]);
            let button = button.or((wait.is_none() && enter(ui)).then_some(0));
            if cross(ui) { Some(1) } else { button }
        });
        if modal.inner == Some(0) {
            for (game, name) in games.into_iter().zip(names) {
                self.start_uninstall_bg(ctx, ui.ctx().clone(), game, name);
            }
        }
        if modal.inner.is_some() || modal.should_close() {
            self.steam.side.uninstalling.clear();
        }
    }

    /// A link asks for a check of a game's files.
    pub(crate) fn steam_verify_question(&mut self, ui: &mut Ui, ctx: &mut Ctx, game: &InstalledGame) -> bool {
        let modal = w::modal(ui.ctx(), egui::Id::unique(("steam-verify", game.app_id))).show(ui.ctx(), |ui| {
            ui.set_width(460.0);
            s::dialog_title(ui, &t!("Verify the files of {name}?", name = game.name), false);
            s::dialog_text(ui, t!("A steam:// link asked for this. Files that differ from Steam's copy are downloaded again, so mods and edits made to them are lost."));
            s::dialog_choice(ui, &[(t!("Verify game files"), Look::Blue, true), (t!("Cancel"), Look::Grey, true)], Some(1))
        });
        if modal.inner == Some(0) {
            self.start_verify(ctx, game);
        }
        if modal.inner.is_some() || modal.should_close() {
            self.dialog = None;
        }
        true
    }

    /// Two versions of a save, before a game starts.
    pub(crate) fn steam_cloud_conflict_dialog(&mut self, ui: &mut Ui, _t: &Theme, ctx: &mut Ctx) -> bool {
        let Some(hold) = &self.cloud_hold else {
            self.steam.dialogs.keep_cloud = None;
            return true;
        };
        let name = ctx.state.app_name(hold.app).unwrap_or_default();
        let conflicts = &hold.report.conflicts;
        let files = conflicts.iter().map(|c| c.name.rsplit(['/', '%']).next().unwrap_or(&c.name)).collect::<Vec<_>>().join("\n");
        let newest = |of: fn(&model::CloudConflict) -> u64| conflicts.iter().map(of).max().filter(|t| *t > 0).map(|t| ui::date_time(crate::bigpicture::system::local_time(t)));
        let sides = [
            (true, t!("Cloud Save"), g::CLOUD, newest(|c| c.cloud_time)),
            (false, t!("Local Save"), g::DRIVE, newest(|c| c.local_time)),
        ];
        let keep = &mut self.steam.dialogs.keep_cloud;
        let modal = w::modal(ui.ctx(), egui::Id::unique(("steam-cloud-conflict", hold.app))).show(ui.ctx(), |ui| {
            ui.set_width(s::dialog_width(ui.ctx(), 692.0));
            ui.spacing_mut().item_spacing.y = 0.0;
            let mark = Rect::from_min_size(ui.cursor().min - vec2(0.0, 1.0), Vec2::splat(30.0));
            g::paint(ui, mark, g::ALERT, Color32::WHITE);
            ui.horizontal(|ui| {
                ui.add_space(38.0);
                s::dialog_title(ui, t!("Cloud Conflict"), false);
            });
            // In a small window the buttons stay in sight. There they stand under each other.
            let foot = if ui.available_width() < 440.0 { 128.0 } else { 48.0 };
            let room = ui.ctx().content_rect().height() - foot - 104.0;
            egui::ScrollArea::vertical().max_height(room.max(80.0)).show(ui, |ui| {
                s::dialog_text(ui, &t!("Your {name} saves on this device and in Steam Cloud are not the same. Choose which ones to keep: they go to both places and replace the others.", name = name));
                ui.add_space(6.0);
                s::dialog_text(ui, t!("Aurora keeps a backup of the other one."));
                ui.add_space(10.0);
                ui.label(egui::RichText::new(t!("The app won't start until you choose one of them")).font(w::font(14.0)).color(PALE));
                ui.add_space(12.0);
                for (cloud, title, glyph, time) in &sides {
                    if save_row(ui, *keep == Some(*cloud), title, *glyph, time.as_deref(), &files) {
                        *keep = Some(*cloud);
                    }
                    ui.add_space(12.0);
                }
                // The place of the text is there before a choice is made.
                let about = match keep {
                    Some(true) => t!("The files in Steam Cloud will replace your saves on this device"),
                    Some(false) => t!("The files on this device will replace your saves in Steam Cloud"),
                    None => " ",
                };
                s::dialog_text(ui, about);
            });
            let buttons = [(t!("Continue"), Look::Blue, keep.is_some()), (t!("Play without syncing"), Look::Grey, true), (t!("Cancel"), Look::Grey, true)];
            s::dialog_buttons(ui, &buttons)
        });
        let choice = match modal.inner {
            Some(0) if *keep == Some(true) => 1,
            Some(0) => 2,
            Some(1) => 3,
            Some(_) => 0,
            None if ui.input(|i| i.key_pressed(egui::Key::Escape)) => 0,
            None => return true,
        };
        self.settle_saves(ctx, choice);
        true
    }

    /// The notice before the first start of a game with Steam DRM.
    pub(crate) fn steam_drm_notice(&mut self, _ui: &mut Ui, _t: &Theme, _ctx: &mut Ctx) -> bool {
        false
    }

    /// Whose copy of a game to use, in a Steam family.
    pub(crate) fn steam_preferred_copy_dialog(&mut self, _ui: &mut Ui, _t: &Theme, _ctx: &mut Ctx) -> bool {
        false
    }
}

fn label_id(ui: &Ui) -> egui::Id {
    ui.scope_id().with("required")
}

/// The light in the corner of a dialog, for the dialog that is a window.
fn corner_light(rect: Rect) -> egui::Mesh {
    let reach = 0.6 * rect.size().length();
    s::shaded(rect, 16, 12, 0.0, |p| {
        let k = (1.0 - p.distance(rect.min) / reach).max(0.0);
        Color32::from_rgba_unmultiplied(0x4a, 0x51, 0x5c, (102.0 * k) as u8)
    })
}

/// A title over a part of the install window.
fn heading(ui: &mut Ui, text: &str) -> Rect {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 32.0), Sense::hover());
    let text = caps(ui.painter(), text, Color32::WHITE, rect.width() - 40.0);
    s::galley(ui.painter(), rect.left_center(), Align::Min, text, Color32::WHITE);
    ui.add_space(8.0);
    rect
}

/// The game that is installed, between two lines.
pub(super) fn product(ui: &mut Ui, id: AppId, name: &str, size: u64) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 58.0), Sense::hover());
    let p = ui.painter();
    for y in [rect.top(), rect.bottom() - 1.0] {
        p.rect_filled(Rect::from_min_size(pos2(rect.left(), y), vec2(rect.width(), 1.0)), SQUARE, hex(0x67707b).gamma_multiply(0.302));
    }
    let picture = Rect::from_min_size(rect.min + vec2(0.0, 9.0), vec2(88.0, 40.0));
    if !w::paint_cover(ui, picture, &art::header(id), SQUARE) {
        ui.painter().rect_filled(picture, SQUARE, s::MENU);
    }
    let p = ui.painter();
    let mut end = rect.right();
    if size > 0 {
        let text = caps(p, &ui::bytes_short(size, 2), SOFT, 200.0);
        end = s::galley(p, pos2(end, picture.center().y), Align::Max, text, SOFT).left().min(end - 68.0);
    }
    let left = picture.right() + 8.0;
    s::galley(p, pos2(left, picture.center().y), Align::Min, s::cut(p, name, w::font(14.0), SOFT, end - left - 8.0), SOFT);
}

/// One of the two saves. True when it was clicked.
fn save_row(ui: &mut Ui, on: bool, title: &str, glyph: g::Glyph, time: Option<&str>, files: &str) -> bool {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 76.0), Sense::hover());
    let resp = spot(ui, title, rect, Role::RadioButton, title);
    ui.painter().rect_filled(rect, 2.0, if resp.hovered() { hex(0x464d58) } else { s::MENU });
    let y = rect.center().y;
    let dot = pos2(rect.left() + 37.0, y);
    if on {
        ui.painter().circle_filled(dot, 10.0, s::BLUE);
        ui.painter().circle_filled(dot, 4.0, Color32::WHITE);
    } else {
        ui.painter().circle_filled(dot, 10.0, hex(0x0e141b));
    }
    g::paint(ui, Rect::from_center_size(pos2(dot.x + 40.0, y), Vec2::splat(30.0)), glyph, Color32::WHITE);
    let left = dot.x + 70.0;
    s::line(ui.painter(), pos2(left, y - 12.0), Align::Min, title, s::font_light(16.0), Color32::WHITE);
    let when = t!("Modified {when}", when = time.unwrap_or(t!("Unknown")));
    s::line(ui.painter(), pos2(left, y + 13.0), Align::Min, &when, s::font_light(16.0), PALE);
    s::focus(ui, &resp, rect, 2.0);
    resp.on_hover_text(files).clicked()
}

impl Offer {
    fn new(program: Program) -> Self {
        Self { icon: program.icon.as_deref().map(crate::local_art::uri), program, steam_app_id: None, start_dir: String::new(), ticked: false }
    }
}

impl Programs {
    /// The window. `Some(true)`: add what has a tick; `Some(false)`: close.
    fn show(&mut self, ui: &mut Ui) -> Option<bool> {
        ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
        let area = ui.max_rect();
        let title = Rect::from_min_size(area.min, vec2(area.width(), 28.0));
        s::line(ui.painter(), title.left_center(), Align::Min, t!("Add Non-Steam Game|steam"), w::font_bold(22.0), Color32::WHITE);
        s::line(ui.painter(), pos2(area.left(), title.bottom() + 15.5), Align::Min, t!("Tick the programs you want in your Steam library"), w::font(14.0), SOFT);
        ui.add_space(74.0);
        s::input(ui, &mut self.search, t!("Search list…"), area.width(), false);
        ui.add_space(8.0);

        // The columns are parts of the width between the borders.
        let table = Rect::from_min_max(pos2(area.left(), ui.cursor().top()), pos2(area.right(), area.bottom() - 48.0));
        let wide = table.width() - 2.0;
        let columns = [0.11 * wide / 1.05, 0.43 * wide / 1.05 + 4.0].map(|x| table.left() + 1.0 + x);
        let head = table.with_max_y(table.top() + 40.0);
        ui.painter().rect_filled(table, SQUARE, hex(0x0e141b));
        ui.painter().rect_filled(Rect::from_min_max(head.min + Vec2::splat(1.0), pos2(head.right() - 1.0, head.bottom())), SQUARE, s::MENU);
        for (by_place, label, from, to) in [(false, t!("Program|steam"), columns[0], columns[1]), (true, t!("Location|steam"), columns[1], table.right())] {
            let resp = spot(ui, ("by", by_place), Rect::from_min_max(pos2(from, head.top()), pos2(to, head.bottom())), Role::Button, label);
            let color = if resp.hovered() { SOFT } else { s::TEXT };
            let end = s::line(ui.painter(), pos2(from, head.center().y), Align::Min, &label.to_uppercase(), w::font_medium(13.0), color).right();
            if self.by_place == by_place {
                let k = if self.descending { -1.0 } else { 1.0 };
                let tip = pos2(end + 13.0, head.center().y - 3.0 * k);
                ui.painter().add(egui::Shape::convex_polygon(vec![tip, tip + vec2(6.0, 6.0 * k), tip + vec2(-6.0, 6.0 * k)], color, Stroke::NONE));
            }
            if resp.clicked() {
                self.descending = self.by_place == by_place && !self.descending;
                self.by_place = by_place;
            }
        }

        let list = Rect::from_min_max(pos2(table.left() + 1.0, head.bottom() + 1.0), table.max - Vec2::splat(1.0));
        ui.painter().rect_filled(list, SQUARE, s::CARD);
        let shown = self.shown();
        let mut inner = ui.new_child(egui::UiBuilder::new().max_rect(list));
        inner.set_clip_rect(list.intersect(ui.clip_rect()));
        egui::ScrollArea::vertical().auto_shrink(false).show_rows(&mut inner, 34.0, shown.len(), |ui, rows| {
            ui.spacing_mut().item_spacing.y = 0.0;
            for i in rows {
                program_row(ui, &mut self.list[shown[i]], columns);
            }
        });
        w::gradient(ui.painter(), list.with_max_y(list.top() + 4.0), Color32::from_black_alpha(0x40), Color32::TRANSPARENT, false);

        let foot = Rect::from_min_max(pos2(area.left(), area.bottom() - 34.0), pos2(area.right(), area.bottom() - 2.0));
        let mut left = ui.new_child(egui::UiBuilder::new().max_rect(foot));
        if s::button_sized(&mut left, t!("Browse…|steam"), Look::Grey, 32.0, 14.0, 124.0).clicked() {
            self.search.clear();
            self.browse();
        }
        let mut right = ui.new_child(egui::UiBuilder::new().id_salt("foot").max_rect(foot).layout(Layout::right_to_left(Align::Min)));
        right.spacing_mut().item_spacing.x = 10.0;
        let cancel = s::button_sized(&mut right, t!("Cancel"), Look::Grey, 32.0, 14.0, 124.0).clicked();
        let any = self.list.iter().any(|o| o.ticked);
        let add = right.add_enabled_ui(any, |ui| s::button_sized(ui, t!("Add Selected Programs"), Look::Blue, 32.0, 14.0, 124.0)).inner.clicked();
        if add {
            Some(true)
        } else {
            (cancel || ui.input(|i| i.key_pressed(egui::Key::Escape))).then_some(false)
        }
    }

    /// The rows that match the search, in their order.
    fn shown(&self) -> Vec<usize> {
        let search = self.search.trim().to_lowercase();
        let of = |i: usize| &self.list[i].program;
        let found = |i: &usize| of(*i).name.to_lowercase().contains(&search) || of(*i).command.to_lowercase().contains(&search);
        let mut rows: Vec<usize> = (0..self.list.len()).filter(found).collect();
        rows.sort_by(|a, b| {
            let order = if self.by_place { model::cmp_ignore_case(&of(*a).command, &of(*b).command) } else { model::cmp_ignore_case(&of(*a).name, &of(*b).name) };
            if self.descending { order.reverse() } else { order }
        });
        rows
    }

    /// Add a file that the player picks to the list, with its tick.
    fn browse(&mut self) {
        // Linux programs often have no extension (or are AppImages): show everything there.
        let dialog = rfd::FileDialog::new().set_title(t!("Add Non-Steam Game|steam"));
        let dialog = if cfg!(windows) { dialog.add_filter("Programs", &["exe", "bat", "cmd", "lnk"]) } else { dialog };
        let Some(exe) = dialog.pick_file() else { return };
        self.tick(exe);
    }

    fn tick(&mut self, exe: PathBuf) {
        if let Some(there) = self.list.iter_mut().find(|o| o.program.exe == exe && o.program.args.is_empty()) {
            there.ticked = true;
            return;
        }
        let name = exe.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        let program = Program { name, command: exe.display().to_string(), exe, ..Default::default() };
        self.list.push(Offer { ticked: true, ..Offer::new(program) });
    }
}

/// A program: a tick, its picture, its name and its command.
fn program_row(ui: &mut Ui, offer: &mut Offer, columns: [f32; 2]) {
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::hover());
    let program = &offer.program;
    let id = ui.scope_id().with((&program.exe, &program.args, &program.name));
    let resp = ui.interact(row, id, Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
    resp.widget_info(|| WidgetInfo::selected(Role::CheckBox, true, offer.ticked, &program.name));
    if resp.clicked() {
        offer.ticked = !offer.ticked;
    }
    if resp.hovered() {
        ui.painter().rect_filled(row, SQUARE, s::MENU.gamma_multiply(0.5));
    }
    let y = row.center().y;
    let tick = Rect::from_min_size(pos2(row.left() + 8.0, y - 11.0), Vec2::splat(22.0));
    let k = ui.ctx().animate_bool_with_time(id.with("on"), offer.ticked, 0.18);
    s::check_mark(ui.painter(), tick, k, resp.hovered(), true);
    if let Some(icon) = &offer.icon {
        let at: Pos2 = pos2(row.left() + 51.0, y);
        w::paint_contain(ui, Rect::from_center_size(at, Vec2::splat(26.0)), icon, Align2::CENTER_CENTER);
    }
    let p = ui.painter();
    let left = columns[0] + 8.0;
    let name = s::cut(p, &program.name, w::font_medium(13.0), s::TEXT, columns[1] - left - 8.0);
    s::galley(p, pos2(left, y), Align::Min, name, s::TEXT);
    let dim = s::TEXT.gamma_multiply(0.5);
    let format = egui::TextFormat { italics: true, ..egui::TextFormat::simple(w::font(12.0), dim) };
    let command = s::cut_job(p, egui::text::LayoutJob::single_section(program.command.clone(), format), row.right() - columns[1] - 14.0);
    s::galley(p, pos2(columns[1], y), Align::Min, command, dim);
    s::focus(ui, &resp, tick, 2.0);
}

#[cfg(test)]
mod tests {
    use super::super::bench::{Bench, Painted, press};
    use super::*;
    use egui::{Event, PointerButton};

    /// Two frames of a dialog a quarter of a second apart, the last one with these events.
    fn draw(bench: &mut Bench, events: Vec<Event>, dialog: fn(&mut Library, &mut Ui, &Theme, &mut Ctx) -> bool) -> Painted {
        let (egui, theme) = (bench.egui.clone(), bench.theme.clone());
        let mut painted = Painted::default();
        for events in [vec![], events] {
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, bench.size)), predicted_dt: 0.25, events, ..Default::default() };
            let mut out = bench.with(|library, ctx| egui.run_ui(input, |ui| _ = dialog(library, ui, &theme, ctx)));
            out.textures_delta.clear();
            painted = Painted::default();
            out.shapes.iter().for_each(|s| painted.walk(&s.shape));
        }
        painted
    }

    fn click(bench: &mut Bench, at: Pos2, dialog: fn(&mut Library, &mut Ui, &Theme, &mut Ctx) -> bool) {
        for events in [vec![Event::PointerMoved(at)], vec![press(PointerButton::Primary, at, true)], vec![press(PointerButton::Primary, at, false)]] {
            draw(bench, events, dialog);
        }
    }

    #[test]
    fn a_new_collection_needs_a_name() {
        let mut bench = Bench::new(&[(1, 0, 0)], 1);
        let naming: fn(&mut Library, &mut Ui, &Theme, &mut Ctx) -> bool = |l, ui, t, cx| l.steam_naming_dialog(ui, t, cx);
        bench.library.naming = Some(Naming { games: [1].into(), ..Default::default() });
        let painted = draw(&mut bench, vec![], naming);
        // 600 points wide, and the button over the left half of the tray.
        let create = painted.text("CREATE COLLECTION").center();
        assert!((create.x + 148.0 - bench.size.x / 2.0).abs() < 1.0);
        assert!(painted.rects.iter().any(|r| r.0.width() == 600.0 && r.1 == Color32::from_white_alpha(0x11)));
        click(&mut bench, create, naming);
        assert!(bench.library.naming.is_some() && bench.library.collections.is_empty());
        bench.library.naming = Some(Naming { name: " With friends ".into(), games: [1].into(), ..Default::default() });
        click(&mut bench, create, naming);
        assert!(bench.library.naming.is_none());
        let made = &bench.library.collections[0];
        assert_eq!((made.name.as_str(), made.games.iter().collect::<Vec<_>>()), ("With friends", vec![&1]));
    }

    #[test]
    fn a_dynamic_collection_is_made_from_filters_or_without_any() {
        let mut bench = Bench::new(&[(1, 0, 0)], 0);
        let naming: fn(&mut Library, &mut Ui, &Theme, &mut Ctx) -> bool = |l, ui, t, cx| l.steam_naming_dialog(ui, t, cx);
        bench.library.naming = Some(Naming { name: "Later".into(), ..Default::default() });
        let painted = draw(&mut bench, vec![], naming);
        // Two choices of 288 beside each other, 8 apart.
        let at = |text: &str| painted.text(text).center().x;
        assert!((at("CREATE DYNAMIC COLLECTION") - 10.5 - at("CREATE COLLECTION") - 296.0).abs() < 1.0);
        click(&mut bench, painted.text("CREATE DYNAMIC COLLECTION").center(), naming);
        assert_eq!(bench.library.collections[0].dynamic.as_ref().unwrap().steam.filter, filter::blank());
        assert!(bench.library.steam.collections.editing, "its filters are chosen on its page");
        assert_eq!(bench.library.collections_view, Some(CollectionsView::Detail(0)));

        // The filters of the panel, under a name that is there already.
        let mut spec = filter::blank();
        spec["filterGroups"][1]["rgOptions"] = serde_json::json!([4]);
        bench.library.naming = Some(Naming { name: "later ".into(), filter: Some(spec.clone()), ..Default::default() });
        let painted = draw(&mut bench, vec![], naming);
        assert!(painted.has("Unplayed") && painted.has("SELECTED FILTERS") && !painted.has("CREATE COLLECTION"));
        click(&mut bench, painted.text("Save").center(), naming);
        let question = draw(&mut bench, vec![], naming);
        assert!(question.has("Collection “later” already exists. Overwrite?"));
        assert_eq!(bench.library.collections[0].name, "Later", "nothing happens before the answer");
        click(&mut bench, question.text("OK").center(), naming);
        assert_eq!(bench.library.collections.len(), 1);
        assert_eq!((bench.library.collections[0].name.as_str(), &bench.library.collections[0].dynamic.as_ref().unwrap().steam.filter), ("later", &spec));
    }

    #[test]
    fn the_dialog_for_a_name_is_the_same_after_a_question() {
        let mut bench = Bench::new(&[(1, 0, 0)], 0);
        let naming: fn(&mut Library, &mut Ui, &Theme, &mut Ctx) -> bool = |l, ui, t, cx| l.steam_naming_dialog(ui, t, cx);
        bench.library.collections = vec![Collection { name: "Later".into(), games: [1].into(), ..Default::default() }];
        // A name that is taken, and two that Steam has for lists of its own.
        for (name, button) in [("Later", "Cancel"), ("favorites", "OK"), ("EA Play ", "OK")] {
            bench.library.naming = Some(Naming { name: name.into(), ..Default::default() });
            let painted = draw(&mut bench, vec![], naming);
            click(&mut bench, painted.text("CREATE DYNAMIC COLLECTION").center(), naming);
            let question = draw(&mut bench, vec![], naming);
            assert!(question.has("Save as Dynamic Collection"));
            assert_eq!(question.has(&format!("The collection “{}” can't be replaced. Use another name for this one.", name.trim())), button == "OK", "{name}");
            click(&mut bench, question.text(button).center(), naming);
            let painted = draw(&mut bench, vec![], naming);
            assert!(painted.has("New Collection") && painted.has(name) && painted.has("CREATE COLLECTION") && painted.has("CREATE DYNAMIC COLLECTION"), "{:?}", painted.texts);
            assert!(!bench.library.steam.collections.editing);
        }
        assert_eq!(bench.library.collections.len(), 1);
        // The other choice is still open.
        bench.library.naming.as_mut().unwrap().name = "Sooner".into();
        let painted = draw(&mut bench, vec![], naming);
        click(&mut bench, painted.text("CREATE COLLECTION").center(), naming);
        assert!(bench.library.collections[1].name == "Sooner" && bench.library.collections[1].dynamic.is_none());

        // A new name for one that is there already is given up.
        bench.library.naming = Some(Naming { index: Some(1), name: "Hidden".into(), ..Default::default() });
        let painted = draw(&mut bench, vec![], naming);
        click(&mut bench, painted.text("Save").center(), naming);
        let question = draw(&mut bench, vec![], naming);
        assert!(question.has("Save as Collection"));
        click(&mut bench, question.text("OK").center(), naming);
        assert!(bench.library.naming.is_none());
        assert_eq!(bench.library.collections[1].name, "Sooner");
    }

    #[test]
    fn a_name_has_as_many_letters_as_steam_takes() {
        let mut bench = Bench::new(&[(1, 0, 0)], 0);
        let naming: fn(&mut Library, &mut Ui, &Theme, &mut Ctx) -> bool = |l, ui, t, cx| l.steam_naming_dialog(ui, t, cx);
        for (name, typed, wanted) in [("", 40, 32), ("é", 40, 32), ("a name of forty letters that came from el", 1, 41)] {
            bench.library.naming = Some(Naming { name: name.into(), ..Default::default() });
            let painted = draw(&mut bench, vec![], naming);
            let over = painted.text("NAME OF THIS COLLECTION");
            click(&mut bench, over.left_bottom() + vec2(20.0, 24.0), naming);
            draw(&mut bench, vec![Event::Text("x".repeat(typed))], naming);
            assert_eq!(bench.library.naming.as_ref().unwrap().name.chars().count(), wanted);
        }
    }

    #[test]
    fn a_game_goes_to_the_folder_that_was_clicked() {
        let mut bench = Bench::new(&[(1, 0, 0)], 0);
        let top = std::env::temp_dir().join(format!("sir-install-{}", std::process::id()));
        let folders = [top.join("one"), top.join("two")];
        folders.iter().for_each(|f| std::fs::create_dir_all(f).unwrap());
        bench.local.libraries = folders.to_vec();
        let install: fn(&mut Library, &mut Ui, &Theme, &mut Ctx) -> bool = Library::steam_install_dialog;
        let open = |bench: &mut Bench| bench.library.install_dialog = Some(InstallDialog {
            app: 1, libraries: folders.to_vec(), library: folders[0].clone(), found: None, desktop: false, platform: "linux".into(), choose_platform: false, now: true, also: Vec::new(),
        });
        open(&mut bench);
        let painted = draw(&mut bench, vec![], install);
        // The size of Steam's window, less 24 points at each side.
        // The start of a long path is cut, never its last folder.
        let row = |path: &PathBuf| painted.texts.iter().find(|t| t.1.ends_with(&format!("{}{}", std::path::MAIN_SEPARATOR, path.file_name().unwrap().display()))).unwrap().0.center();
        assert!((row(&folders[1]).y - row(&folders[0]).y - 54.0).abs() < 1.0);
        assert!(painted.rects.iter().any(|r| r.0.size() == vec2(492.0, 46.0) && r.1 == s::BLUE));
        let button = painted.text("Install").center();
        click(&mut bench, row(&folders[1]), install);
        assert_eq!(bench.library.install_dialog.as_ref().unwrap().library, folders[1]);
        click(&mut bench, painted.texts.iter().filter(|t| t.1 == "Install").map(|t| t.0.center()).fold(button, |a, b| if b.y > a.y { b } else { a }), install);
        assert!(bench.library.install_dialog.is_none());
        // Only now that it is in the queue can it go before the others.
        assert!(matches!(&bench.sent[..], [Command::Install(r), Command::StartDownload { app_id: 1 }] if r.app_id == 1 && r.library == folders[1]));
        // Steam's own client gets it instead, and nothing goes into the queue.
        open(&mut bench);
        bench.sent.clear();
        bench.actions.clear();
        let other = draw(&mut bench, vec![], install).text("Install from another PC (Steam)").center();
        click(&mut bench, other, install);
        assert!(bench.library.install_dialog.is_none() && bench.sent.is_empty());
        assert!(matches!(bench.actions[..], [extensions::Action::HandOver(client::Errand::Install(1))]), "{:?}", bench.actions);
        assert!(bench.library.shortcut_after_install.is_empty());
        // The tick counts for that way too, and one from an earlier try doesn't.
        for desktop in [true, false] {
            open(&mut bench);
            bench.library.install_dialog.as_mut().unwrap().desktop = desktop;
            click(&mut bench, other, install);
            assert_eq!(bench.library.shortcut_after_install.contains_key(&1), desktop);
        }
        let _ = std::fs::remove_dir_all(&top);
    }

    // A file of 2 TB without content takes room on Windows.
    #[cfg(unix)]
    #[test]
    fn a_game_goes_back_to_its_files() {
        let mut bench = Bench::new(&[(1, 0, 0), (2, 0, 0)], 0);
        let top = std::env::temp_dir().join(format!("sir-install-found-{}", std::process::id()));
        let folders = [top.join("one"), top.join("two")];
        folders.iter().for_each(|f| std::fs::create_dir_all(f).unwrap());
        bench.local.libraries = folders.to_vec();
        // Whichever is the usual one, the files are in the other.
        let usual = bench.with(|_, ctx| InstallDialog::new(1, ctx)).library;
        let other = folders.iter().find(|f| **f != usual).unwrap().clone();
        std::fs::create_dir_all(other.join("steamapps/common/Game 1")).unwrap();
        std::fs::write(other.join("steamapps/common/Game 1/game.pak"), "x").unwrap();
        // It needs more than the disk has free.
        let depot = model::DepotInfo { id: 5, manifests: vec![("public".into(), 1, fs4_free(&top).unwrap() + (1 << 40))], ..Default::default() };
        bench.state.apps.as_mut().unwrap().get_mut(&1).unwrap().depots = vec![depot];
        assert!(bench.with(|_, ctx| InstallDialog::new(2, ctx)).found.is_none());
        let install: fn(&mut Library, &mut Ui, &Theme, &mut Ctx) -> bool = Library::steam_install_dialog;
        let open = |bench: &mut Bench| {
            let dialog = bench.with(|_, ctx| InstallDialog::new(1, ctx));
            let found = dialog.found.clone().unwrap();
            assert_eq!((&dialog.library, &found.library), (&other, &other));
            while found.size.get().is_none() {
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            bench.library.install_dialog = Some(dialog);
            draw(bench, vec![], install)
        };
        // One small file takes no part of that.
        let line = "The folder of this game already has files here.";
        let painted = open(&mut bench);
        assert!(!painted.has(line) && painted.has("NOT ENOUGH SPACE"), "{:?}", painted.texts);
        // Most of the game does (a file without content takes no room).
        std::fs::File::create(other.join("steamapps/common/Game 1/big.pak")).unwrap().set_len(2 << 40).unwrap();
        let painted = open(&mut bench);
        assert!(painted.has(line) && !painted.has("NOT ENOUGH SPACE"), "{:?}", painted.texts);
        // Until they are counted, and in another library, the room has to be free.
        bench.library.install_dialog.as_mut().unwrap().found.as_mut().unwrap().size = Default::default();
        assert!(draw(&mut bench, vec![], install).has("NOT ENOUGH SPACE"));
        bench.library.install_dialog.as_mut().unwrap().library = usual;
        let painted = draw(&mut bench, vec![], install);
        assert!(!painted.has(line) && painted.has("NOT ENOUGH SPACE"));
        let _ = std::fs::remove_dir_all(&top);
    }

    /// The least window of the interface, four folders and the choice of a version.
    // Only there a game has a choice of versions.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_low_window_has_the_whole_install_dialog() {
        let mut bench = Bench::new(&[(1, 0, 0)], 0);
        bench.size = vec2(1010.0, 600.0);
        let top = std::env::temp_dir().join(format!("sir-install-low-{}", std::process::id()));
        bench.local.libraries = (0..4).map(|n| top.join(n.to_string())).collect();
        bench.local.libraries.iter().for_each(|f| std::fs::create_dir_all(f).unwrap());
        let install: fn(&mut Library, &mut Ui, &Theme, &mut Ctx) -> bool = Library::steam_install_dialog;
        let depot = |id: u32, os: &str| model::DepotInfo { id, os: os.into(), manifests: vec![("public".into(), 1, 1 << 20)], ..Default::default() };
        bench.state.apps.as_mut().unwrap().get_mut(&1).unwrap().depots = vec![depot(1, "windows"), depot(2, "linux")];
        bench.library.install_dialog = Some(bench.with(|_, ctx| InstallDialog::new(1, ctx)));
        (0..3).for_each(|_| _ = draw(&mut bench, vec![], install));
        let painted = draw(&mut bench, vec![], install);
        assert!(painted.has("Linux (native)"));
        let title = painted.texts.iter().filter(|t| t.1 == "Install").map(|t| t.0.top()).fold(f32::MAX, f32::min);
        assert!(title > 24.0 && painted.text("Cancel").bottom() < 600.0 - 24.0, "{title} {:?}", painted.text("Cancel"));
        let _ = std::fs::remove_dir_all(&top);
    }

    #[test]
    fn several_games_go_through_one_dialog() {
        let mut bench = Bench::new(&[(1, 0, 0), (2, 0, 0), (3, 0, 0)], 2);
        let top = std::env::temp_dir().join(format!("sir-installs-{}", std::process::id()));
        std::fs::create_dir_all(&top).unwrap();
        bench.local.libraries = vec![top.clone()];
        let install: fn(&mut Library, &mut Ui, &Theme, &mut Ctx) -> bool = Library::steam_install_dialog;
        let dialog = bench.with(|_, ctx| InstallDialog { also: vec![2, 3], desktop: false, ..InstallDialog::new(1, ctx) });
        bench.library.install_dialog = Some(dialog);
        let painted = draw(&mut bench, vec![], install);
        assert!(painted.has("Game 1, Game 2, and Game 3"));
        let button = painted.texts.iter().filter(|t| t.1 == "Install").map(|t| t.0.center()).max_by(|a, b| a.y.total_cmp(&b.y)).unwrap();
        click(&mut bench, button, install);
        let asked: Vec<AppId> = bench.sent.iter().filter_map(|c| if let Command::Install(r) = c { Some(r.app_id) } else { None }).collect();
        assert_eq!(asked, [1, 2, 3]);

        // Uninstalling names them all and waits for the answer.
        let uninstall: fn(&mut Library, &mut Ui, &Theme, &mut Ctx) -> bool = |l, ui, _, cx| {
            l.steam_uninstall_several(ui, cx);
            true
        };
        bench.library.steam.side.uninstalling = vec![1, 2, 3];
        let painted = draw(&mut bench, vec![], uninstall);
        assert!(painted.has("Game 1\nGame 2"), "game 3 is not installed");
        assert!(bench.library.uninstalling.is_empty());
        click(&mut bench, painted.text("Cancel").center(), uninstall);
        assert!(bench.library.uninstalling.is_empty() && bench.library.steam.side.uninstalling.is_empty());
        let _ = std::fs::remove_dir_all(&top);
    }

    #[test]
    fn a_save_is_chosen_before_the_game_goes_on() {
        let mut bench = Bench::new(&[(1, 0, 0)], 1);
        let conflict: fn(&mut Library, &mut Ui, &Theme, &mut Ctx) -> bool = Library::steam_cloud_conflict_dialog;
        let hold = || {
            let conflicts = vec![model::CloudConflict { name: "SAVE/slot1.sav".into(), local_time: 1_766_000_000, ..Default::default() }];
            CloudHold { app: 1, args: Default::default(), report: model::CloudReport { app_id: 1, conflicts, change: 7, ..Default::default() } }
        };
        bench.library.cloud_hold = Some(hold());
        let painted = draw(&mut bench, vec![], conflict);
        let (go, local) = (painted.text("Continue").center(), painted.text("Local Save").center());
        assert!(painted.has("Modified Unknown"), "the cloud gave no time");
        click(&mut bench, go, conflict);
        assert!(bench.library.cloud_hold.is_some() && bench.sent.is_empty());
        click(&mut bench, local, conflict);
        click(&mut bench, go, conflict);
        assert!(bench.library.cloud_hold.is_none());
        assert!(matches!(&bench.sent[..], [Command::CloudSync { app_id: 1, keep: Some(client::cloud::Keep::Here(7)), then_launch: Some(_), .. }]));
    }

    #[test]
    fn programs_are_searched_sorted_and_ticked_once() {
        let program = |name: &str, command: &str| Offer::new(Program { name: name.into(), command: command.into(), exe: format!("/bin/{name}").into(), ..Default::default() });
        let mut programs = Programs { list: vec![program("Beta", "a"), program("alpha", "c"), program("Gamma", "b")], search: String::new(), by_place: false, descending: false };
        assert_eq!(programs.shown(), [1, 0, 2]);
        programs.descending = true;
        assert_eq!(programs.shown(), [2, 0, 1]);
        (programs.by_place, programs.descending) = (true, false);
        assert_eq!(programs.shown(), [0, 2, 1]);
        programs.search = "GAM".into();
        assert_eq!(programs.shown(), [2]);
        programs.tick("/bin/Beta".into());
        programs.tick("/home/me/Game.x86_64".into());
        programs.tick("/home/me/Game.x86_64".into());
        let ticked: Vec<&str> = programs.list.iter().filter(|o| o.ticked).map(|o| o.program.name.as_str()).collect();
        assert_eq!(ticked, ["Beta", "Game"]);
    }
}
