//! Moving, backing up and restoring a game, and what can be done with a
//! library folder. A child module of `builtin::storage_ui`.

use super::*;
use crate::steam::glyphs as g;
use egui::{Color32, Rect, Sense, Vec2, pos2};
use std::time::Instant;
use ui::steam_style::{self as s, List, Look, hex};

/// Text of these dialogs.
const SOFT: Color32 = hex(0xb8bcbf);
const RED: Color32 = hex(0xde3618);
const GREEN: Color32 = hex(0x59bf40);
/// The star of the usual folder, and warnings.
pub(crate) const YELLOW: Color32 = hex(0xffc82c);
/// Steam's dialogs are at most this wide inside.
const WIDE: f32 = 600.0;
/// The list of a field in a dialog.
const DROP: List = List { fill: s::MENU, pad: [0, 0], row: 30.0, indent: 14.0, text: 13.0 };

/// A library folder and the drive it is on.
#[derive(Clone)]
pub(crate) struct Folder {
    pub path: PathBuf,
    /// The name of the player's own, or the drive.
    pub name: String,
    pub free: u64,
    pub total: u64,
    /// New games go there.
    pub usual: bool,
}

impl Folder {
    /// Its name in at most `width` points.
    pub(crate) fn shown(&self, p: &egui::Painter, format: egui::TextFormat, width: f32) -> std::sync::Arc<egui::Galley> {
        if Path::new(&self.name).is_absolute() {
            s::cut_path(p, &self.name, format, width)
        } else {
            s::cut_job(p, egui::text::LayoutJob::single_section(self.name.clone(), format), width)
        }
    }
}

/// The library folders, looked at again now and then.
#[derive(Default)]
pub(crate) struct Folders {
    list: Vec<Folder>,
    read: Option<Instant>,
}

impl Folders {
    pub(crate) fn get(&mut self, ctx: &Ctx) -> &[Folder] {
        let paths = &ctx.local.libraries;
        if self.read.is_none_or(|at| at.elapsed().as_secs() >= 5) || !self.list.iter().map(|f| &f.path).eq(paths) {
            let usual = local::libraries::default_library();
            self.list = paths.iter().map(|path| Folder {
                name: folder_name(&ctx.local.steam_root, path, paths),
                free: available_space(path).unwrap_or(0),
                total: local::manage::total_space(path).unwrap_or(0),
                usual: usual.as_ref().is_some_and(|u| same_lib(u, path)),
                path: path.clone(),
            }).collect();
            self.read = Some(Instant::now());
        }
        &self.list
    }

    /// Something was changed: look again.
    pub(crate) fn forget(&mut self) {
        self.read = None;
    }
}

/// The name of a folder: the player's own, the drive, or the whole path where
/// two folders are on the same drive.
pub(crate) fn folder_name(root: &Path, path: &Path, all: &[PathBuf]) -> String {
    let own = local::libraries::label(root, path);
    if !own.is_empty() {
        return own;
    }
    let drive = volume(path);
    if all.iter().filter(|p| volume(p) == drive).count() > 1 { path.display().to_string() } else { drive }
}

/// The drive of a folder: where it is mounted, or its letter.
fn volume(path: &Path) -> String {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let device = |p: &Path| p.metadata().ok().map(|m| m.dev());
        let own = device(path);
        let root = path.ancestors().take_while(|p| own.is_some() && device(p) == own).last().unwrap_or(path);
        root.display().to_string()
    }
    #[cfg(not(unix))]
    path.components().next().map_or_else(|| path.display().to_string(), |c| c.as_os_str().to_string_lossy().into_owned())
}

/// What a dialog is asked to do with a library folder.
pub(crate) enum LibraryDialog {
    Rename { path: PathBuf, name: String },
    Remove { path: PathBuf, name: String },
    /// The repair runs on a thread of its own, which leaves its result here.
    Repair { path: PathBuf, result: std::sync::Arc<std::sync::Mutex<Option<Result<usize, String>>>> },
}

impl LibraryDialog {
    /// Repair the folder, and show how it goes.
    pub(crate) fn repair(egui: &egui::Context, path: PathBuf) -> Self {
        let result = std::sync::Arc::new(std::sync::Mutex::new(None));
        let (out, egui, folder) = (result.clone(), egui.clone(), path.clone());
        std::thread::spawn(move || {
            *out.lock().unwrap() = Some(local::libraries::repair_library(&folder));
            egui.request_repaint();
        });
        Self::Repair { path, result }
    }
}

/// A job that a dialog has started: when, and whether it was seen running.
#[derive(Clone, Copy, PartialEq)]
pub(super) struct Job {
    at: Instant,
    seen: bool,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Step {
    Ask,
    /// How far it is.
    Work(f32),
    Done,
    Failed,
}

/// Where a job stands. `part`: the engine says it runs. `done`: its result is
/// on the disk. A job that never shows has failed before it began.
fn step(job: &mut Option<Job>, part: Option<f32>, done: impl FnOnce() -> bool) -> Step {
    if job.is_none() && part.is_some() {
        // It was started in another dialog, which is closed.
        *job = Some(Job { at: Instant::now(), seen: true });
    }
    let Some(job) = job else { return Step::Ask };
    if let Some(part) = part {
        job.seen = true;
        return Step::Work(part);
    }
    if done() {
        Step::Done
    } else if job.seen || job.at.elapsed().as_secs() >= 3 {
        Step::Failed
    } else {
        Step::Work(0.0)
    }
}

/// A paragraph of these dialogs.
fn text(ui: &mut Ui, text: &str, color: Color32) {
    ui.add(egui::Label::new(egui::RichText::new(text).font(w::font(14.0)).color(color).line_height(Some(22.0))).wrap());
}

/// The bar of a job, 8 points high.
fn bar(ui: &mut Ui, part: f32) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::hover());
    let rect = rect.shrink2(vec2(0.0, 8.0));
    ui.painter().rect_filled(rect, 4.0, s::MENU);
    if part > 0.0 {
        ui.painter().rect_filled(rect.with_max_x(rect.left() + (rect.width() * part.min(1.0)).max(8.0)), 4.0, s::BLUE);
    }
}

/// A folder that was picked, in a field that cannot be typed in, and the button
/// that picks another one.
fn picked(ui: &mut Ui, path: Option<&Path>, enabled: bool) -> bool {
    let label = t!("Browse…|steam");
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 12.0;
        let button = ui.painter().layout_no_wrap(label.into(), w::font(14.0), Color32::WHITE).size().x + 20.0;
        let wide = if enabled { ui.available_width() - button - 12.0 } else { ui.available_width() };
        let (rect, resp) = ui.allocate_exact_size(vec2(wide, 42.0), Sense::hover());
        ui.painter().rect_filled(rect, 3.0, hex(0x3b3f48).gamma_multiply(0.5));
        let shown = path.map(|p| p.display().to_string()).unwrap_or_default();
        let galley = s::cut_path(ui.painter(), &shown, egui::TextFormat::simple(s::font_light(14.0), s::TEXT_DIM), wide - 20.0);
        s::galley(ui.painter(), pos2(rect.left() + 10.0, rect.center().y), Align::Min, galley, s::TEXT_DIM);
        if !shown.is_empty() {
            resp.on_hover_text(shown);
        }
        enabled && s::button_sized(ui, label, Look::Grey, 42.0, 14.0, button).clicked()
    }).inner
}

/// A field over the whole width that opens the list of the folders. The last
/// row picks a folder that is not in the list.
fn folder_field(ui: &mut Ui, folders: &[Folder], chosen: &mut Option<PathBuf>, except: Option<&Path>) -> bool {
    let line = |f: &Folder| t!("{drive}: {size} available", drive = f.name, size = ui::bytes(f.free));
    let shown = chosen.as_ref().map_or(String::new(), |c| folders.iter().find(|f| same_lib(&f.path, c)).map_or_else(|| c.display().to_string(), line));
    let (rect, field) = ui.allocate_exact_size(vec2(ui.available_width(), 42.0), Sense::click());
    let field = field.on_hover_cursor(egui::CursorIcon::PointingHand);
    field.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, &shown));
    ui.painter().rect_filled(rect, 3.0, if field.hovered() { hex(0x464d58) } else { hex(0x3b3f48).gamma_multiply(0.5) });
    let galley = s::cut_path(ui.painter(), &shown, egui::TextFormat::simple(w::font(14.0), s::TEXT), rect.width() - 50.0);
    s::galley(ui.painter(), pos2(rect.left() + 12.0, rect.center().y), Align::Min, galley, s::TEXT);
    s::arrow_down(ui.painter(), pos2(rect.right() - 20.0, rect.center().y), hex(0x189cff));
    s::focus(ui, &field, rect, 3.0);
    let mut other = false;
    s::drop_list(&field, DROP, |ui| {
        for folder in folders.iter().filter(|f| except.is_none_or(|e| !same_lib(e, &f.path))) {
            let on = chosen.as_ref().is_some_and(|c| same_lib(c, &folder.path));
            if s::drop_row(ui, DROP, &line(folder), on).clicked() {
                *chosen = Some(folder.path.clone());
                ui.close();
            }
        }
        if s::drop_row(ui, DROP, t!("Let me choose another location"), false).clicked() {
            other = true;
            ui.close();
        }
    });
    other
}

/// Make a folder that the player picks a library. `None`: none was picked, or
/// it cannot be one.
fn new_folder(ctx: &mut Ctx) -> Option<PathBuf> {
    let path = local::library_root_of(&rfd::FileDialog::new().pick_folder()?);
    match local::add_library(&path) {
        Ok(()) => {
            ctx.act(Action::ReloadLocal);
            Some(path)
        }
        Err(e) => {
            ctx.toast(format!("{}: {e}", path.display()));
            None
        }
    }
}

/// Why a game cannot be moved or backed up now.
fn held_up(ctx: &Ctx, app: AppId) -> Option<&'static str> {
    if ctx.state.playing.is_some() && ctx.local.tools.iter().any(|t| t.app_id == app) {
        Some(t!("Close your game first: it may be using this tool."))
    } else if ctx.state.playing == Some(app) {
        Some(t!("Close the game first."))
    } else if is_downloading(ctx, app) {
        Some(t!("Wait for the download to finish first."))
    } else {
        None
    }
}

/// A line that says what is in the way, with its glyph.
fn notice(ui: &mut Ui, text: &str, glyph: g::Glyph, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::hover());
    g::paint(ui, Rect::from_center_size(pos2(rect.left() + 9.0, rect.center().y), Vec2::splat(16.0)), glyph, color);
    let galley = s::cut(ui.painter(), text, w::font(14.0), color, rect.width() - 26.0);
    s::galley(ui.painter(), pos2(rect.left() + 26.0, rect.center().y), Align::Min, galley, color);
}

/// What a move does with the saves and settings in the Proton prefix of the
/// game, and whether that is something to look out for.
pub(super) fn saves_note(game: &InstalledGame, dest: Option<&Path>) -> Option<(&'static str, bool)> {
    Some(match local::manage::prefix_moves(game, dest?)? {
        true => (t!("The saves and settings of the game move too."), false),
        false => (t!("The new folder already has saves and settings of this game. Both stay where they are, and the game will use those in the new folder."), true),
    })
}

/// The frame of these dialogs. True when it was closed with the cross or Escape.
fn frame<R>(ui: &Ui, id: egui::Id, title: &str, danger: bool, add: impl FnOnce(&mut Ui) -> R) -> (R, bool) {
    let shown = w::modal(ui.ctx(), id).show(ui.ctx(), |ui| {
        ui.set_width(WIDE.min(ui.ctx().content_rect().width() - 80.0));
        ui.spacing_mut().item_spacing.y = 0.0;
        let corner = ui.max_rect().right_top() + vec2(24.0, -24.0);
        s::dialog_title(ui, title, danger);
        let out = add(ui);
        (out, s::close_cross(ui, corner))
    });
    shown.inner
}

impl StorageDialog {
    /// Whether the dialog stays open.
    pub(crate) fn steam_show(&mut self, ui: &Ui, _t: &Theme, ctx: &mut Ctx, place: &str) -> Option<bool> {
        Some(match self {
            StorageDialog::Move(d) => d.steam(ui, ctx, place),
            StorageDialog::Backup(d) => d.steam(ui, ctx, place),
            StorageDialog::Restore(d) => d.steam(ui, ctx, place),
            StorageDialog::Library(d) => d.steam(ui, ctx, place),
        })
    }
}

impl MoveDialog {
    fn steam(&mut self, ui: &Ui, ctx: &mut Ctx, place: &str) -> bool {
        let app = self.game.app_id;
        let part = ctx.state.moving.get(&app).map(|p| p.fraction());
        if self.job.is_none() && let Some(p) = ctx.state.moving.get(&app) {
            self.dest = p.to.clone();
        }
        // Only the record of the game in the other folder tells that all is there.
        let record = |lib: &Path| lib.join("steamapps").join(format!("appmanifest_{app}.acf")).is_file();
        let there = || self.dest.as_deref().is_some_and(record) && !record(&self.game.library);
        let step = step(&mut self.job, part, there);
        let folders = self.folders.get(ctx).to_vec();
        let (size, wait) = (self.game.size_on_disk, held_up(ctx, app));
        let fits = step != Step::Ask || self.room(ui.ctx()).1;
        // Once the move has begun, the folders no longer tell what was in them.
        let saves = if step == Step::Ask { saves_note(&self.game, self.dest.as_deref()) } else { self.saves };
        let show_saves = |ui: &mut Ui| {
            if let Some((note, care)) = saves {
                ui.add_space(6.0);
                text(ui, note, if care { YELLOW } else { SOFT });
            }
        };
        let (mut go, mut other) = (false, false);
        let (button, close) = frame(ui, egui::Id::unique(("steam-move", place, app)), t!("Move Content"), false, |ui| {
            match step {
                Step::Ask => {
                    ui.add_space(10.0);
                    text(ui, &t!("Move “{name}” ({size}) to this drive:", name = self.name, size = ui::bytes(size)), SOFT);
                    ui.add_space(6.0);
                    other = folder_field(ui, &folders, &mut self.dest, Some(&self.game.library));
                    show_saves(ui);
                    if let Some(wait) = wait {
                        notice(ui, wait, g::ALERT, YELLOW);
                    } else if !fits {
                        notice(ui, t!("Not enough space|steam"), g::ALERT, YELLOW);
                    }
                }
                Step::Work(part) => {
                    text(ui, &t!("Moving content for “{name}”…", name = self.name), SOFT);
                    bar(ui, part);
                }
                Step::Done => {
                    text(ui, t!("All content moved successfully"), SOFT);
                    show_saves(ui);
                }
                Step::Failed => {
                    text(ui, t!("These apps could not be moved:"), SOFT);
                    text(ui, &format!("- {}", self.name), SOFT);
                }
            }
            let ready = step == Step::Ask && self.dest.is_some() && fits && wait.is_none();
            let ended = matches!(step, Step::Done | Step::Failed);
            s::dialog_buttons(ui, &[(t!("Move|steam"), Look::Blue, ready), (if ended { t!("Close") } else { t!("Cancel") }, Look::Grey, true)])
        });
        if button == Some(0) && let Some(dest_library) = self.dest.clone() {
            go = true;
            ctx.send(Command::MoveGame { game: self.game.clone(), dest_library });
            self.saves = saves;
            self.job = Some(Job { at: Instant::now(), seen: false });
        }
        if other && let Some(path) = new_folder(ctx) {
            if same_lib(&path, &self.game.library) {
                ctx.toast(t!("Choose a different library folder."));
            } else {
                self.dest = Some(path);
            }
        }
        if button == Some(1) && matches!(step, Step::Work(_)) {
            ctx.send(Command::CancelMove { app_id: app });
        }
        if step != Step::Ask {
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
        }
        // The job goes on when the dialog is closed with its cross: the page of the game shows it.
        go || !(close || button.is_some())
    }
}

impl BackupDialog {
    fn steam(&mut self, ui: &Ui, ctx: &mut Ctx, place: &str) -> bool {
        let app = self.game.app_id;
        let part = ctx.state.backing_up.get(&app).map(|p| p.fraction());
        // The list of its files is long, so it is read once.
        if self.job.is_some() && part.is_none() && self.saved.is_none() {
            self.saved = self.target.as_deref().and_then(|t| local::manage::inspect_backup(t).ok()).map(|b| b.total_bytes);
        }
        let step = step(&mut self.job, part, || self.saved.is_some());
        if step == Step::Failed && self.target.is_none() {
            return false; // the dialog it was started in is closed, and a message has said how it ended
        }
        let wait = held_up(ctx, app).or_else(|| no_copy(ctx, app));
        let fits = self.folder.as_deref().and_then(available_space).is_none_or(|free| free >= self.game.size_on_disk);
        let mut pick = false;
        let (button, close) = frame(ui, egui::Id::unique(("steam-backup", place, app)), t!("Backup Game Files"), false, |ui| {
            text(ui, t!("Saves the game's installation files so that you can restore them later. Game saves, settings and other files in the cloud are not part of the backup."), SOFT);
            ui.add_space(16.0);
            if step == Step::Ask {
                text(ui, t!("Put the backup in this folder:"), SOFT);
                ui.add_space(6.0);
            }
            if step == Step::Ask || self.target.is_some() {
                pick = picked(ui, self.target.as_deref(), step == Step::Ask);
            }
            match step {
                Step::Ask if wait.is_some() => notice(ui, wait.unwrap_or_default(), g::ALERT, YELLOW),
                Step::Ask if !fits => notice(ui, t!("Not enough space|steam"), g::ALERT, YELLOW),
                Step::Ask => {}
                Step::Work(part) => {
                    ui.add_space(10.0);
                    text(ui, &t!("Backing up game files… {pct}%", pct = (part * 100.0) as u32), SOFT);
                    bar(ui, part);
                }
                Step::Done => {
                    ui.add_space(6.0);
                    notice(ui, &t!("Backup complete ({size})", size = ui::bytes(self.saved.unwrap_or(0))), g::DONE, GREEN);
                }
                Step::Failed => {
                    ui.add_space(6.0);
                    notice(ui, t!("Failed|storage"), g::ALERT, RED);
                }
            }
            let main = if step == Step::Done { t!("Open Folder|steam") } else { t!("Create Backup") };
            let ready = step == Step::Done || step == Step::Ask && self.target.is_some() && fits && wait.is_none();
            let ended = matches!(step, Step::Done | Step::Failed);
            s::dialog_buttons(ui, &[(main, Look::Blue, ready), (if ended { t!("Close") } else { t!("Cancel") }, Look::Grey, true)])
        });
        if pick && let Some(folder) = rfd::FileDialog::new().pick_folder() {
            self.target = Some(Self::compute_target(&folder, &self.name, app));
            self.folder = Some(folder);
        }
        if step != Step::Ask {
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
        }
        match (button, step) {
            (Some(0), Step::Done) => {
                if let Some(folder) = &self.target {
                    local::open_folder(folder);
                }
                false
            }
            (Some(0), _) => {
                if let Some(dest_dir) = self.target.clone() {
                    ctx.send(Command::BackupGame { game: self.game.clone(), dest_dir });
                    self.job = Some(Job { at: Instant::now(), seen: false });
                }
                true
            }
            (Some(_), Step::Work(_)) => {
                ctx.send(Command::CancelBackup { app_id: app });
                false
            }
            _ => !(close || button.is_some()),
        }
    }
}

impl RestoreDialog {
    fn steam(&mut self, ui: &Ui, ctx: &mut Ctx, place: &str) -> bool {
        let now = ctx.state.restoring.as_ref().map(|r| (r.fraction(), r.done_bytes, r.total_bytes));
        let step = step(&mut self.job, now.map(|n| n.0), || false);
        if step == Step::Failed {
            return false; // it has ended, and a message has said how
        }
        let folders = self.folders.get(ctx).to_vec();
        let found = self.inspected.as_ref().and_then(|r| r.as_ref().ok());
        let there = found.is_some_and(|info| {
            self.dest_library.as_ref().is_some_and(|lib| ctx.local.games.iter().any(|g| g.app_id == info.app_id && same_lib(&g.library, lib)))
        });
        let fits = self.dest_library.as_deref().and_then(available_space).is_none_or(|free| free >= found.map_or(0, |i| i.total_bytes));
        let (mut pick, mut other) = (false, false);
        let (button, close) = frame(ui, egui::Id::unique(("steam-restore", place)), t!("Restore From Backup"), false, |ui| {
            if let Step::Work(part) = step {
                text(ui, t!("Restoring from backup…"), SOFT);
                if let Some((_, done, total)) = now {
                    text(ui, &t!("{done} of {total}", done = ui::bytes(done), total = ui::bytes(total)), SOFT);
                }
                bar(ui, part);
                return s::dialog_buttons(ui, &[(t!("Cancel"), Look::Grey, true)]).map(|_| 1);
            }
            text(ui, t!("Install the backup from this folder:"), SOFT);
            ui.add_space(6.0);
            pick = picked(ui, self.backup_dir.as_deref(), true);
            match &self.inspected {
                Some(Ok(info)) => {
                    ui.add_space(20.0);
                    let size = if info.total_bytes > 0 { format!(" ({})", ui::bytes(info.total_bytes)) } else { String::new() };
                    text(ui, &format!("{} {}{size}", t!("Steam backups found for:"), info.name), SOFT);
                    ui.add_space(12.0);
                    // Steam goes on to its install window, which asks for the place.
                    s::field_title(ui, t!("Install to:"));
                    other = folder_field(ui, &folders, &mut self.dest_library, None);
                    if there {
                        notice(ui, t!("This game is already installed in this library folder."), g::ALERT, YELLOW);
                    } else if !fits {
                        notice(ui, t!("Not enough space|steam"), g::ALERT, YELLOW);
                    }
                }
                Some(Err(e)) => {
                    ui.add_space(6.0);
                    text(ui, &i18n::tr_dyn(e), RED);
                }
                None => {}
            }
            let ready = found.is_some() && self.dest_library.is_some() && fits && !there;
            s::dialog_buttons(ui, &[(t!("Restore Backup"), Look::Blue, ready), (t!("Cancel"), Look::Grey, true)])
        });
        if pick && let Some(folder) = rfd::FileDialog::new().pick_folder() {
            self.inspected = Some(local::manage::inspect_backup(&folder));
            self.backup_dir = Some(folder);
        }
        if other && let Some(path) = new_folder(ctx) {
            self.dest_library = Some(path);
        }
        if let Step::Work(_) = step {
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
            if button.is_some() {
                ctx.send(Command::CancelRestore);
            }
            return !(close || button.is_some());
        }
        if button == Some(0) && let (Some(backup_dir), Some(dest_library)) = (self.backup_dir.clone(), self.dest_library.clone()) {
            ctx.send(Command::RestoreGame { backup_dir, dest_library });
            self.job = Some(Job { at: Instant::now(), seen: false });
            return true;
        }
        !(close || button.is_some())
    }
}

impl LibraryDialog {
    fn steam(&mut self, ui: &Ui, ctx: &mut Ctx, place: &str) -> bool {
        let id = egui::Id::unique(("steam-library-folder", place));
        let root = ctx.local.steam_root.clone();
        // Steam writes its list from memory: a change would be lost.
        let locked = client::steam_settings_locked();
        match self {
            LibraryDialog::Rename { path, name } => {
                let (button, close) = frame(ui, id, t!("Rename Library"), false, |ui| {
                    s::field_title(ui, t!("Name shown for this library folder:"));
                    let field = s::input(ui, name, "", ui.available_width(), false);
                    w::autofocus(&field, true);
                    let enter = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    if let Some(why) = locked {
                        notice(ui, &i18n::tr_dyn(why), g::ALERT, YELLOW);
                    }
                    let button = s::dialog_buttons(ui, &[(t!("OK"), Look::Blue, locked.is_none()), (t!("Cancel"), Look::Grey, true)]);
                    button.or((enter && locked.is_none()).then_some(0))
                });
                if button == Some(0) && let Err(e) = local::libraries::set_label(&root, path, name) {
                    ctx.toast(e.to_string());
                }
                !(close || button.is_some())
            }
            LibraryDialog::Remove { path, name } => {
                let user = in_use(ctx, path);
                let (button, close) = frame(ui, id, t!("Remove Library"), true, |ui| {
                    s::dialog_text(ui, &t!("Stop using “{name}” as a library folder?", name = name));
                    ui.add_space(12.0);
                    s::dialog_text(ui, t!("Nothing in the folder is deleted. Adding it again brings its games back."));
                    if let Some(user) = &user {
                        notice(ui, &t!("{name} is using this drive, so it can't be removed now", name = user), g::ALERT, YELLOW);
                    } else if let Some(why) = locked {
                        notice(ui, &i18n::tr_dyn(why), g::ALERT, YELLOW);
                    }
                    s::dialog_buttons(ui, &[(t!("OK"), Look::Red, user.is_none() && locked.is_none()), (t!("Cancel"), Look::Grey, true)])
                });
                if button == Some(0) {
                    match local::libraries::remove_library(&root, path) {
                        Ok(()) => ctx.act(Action::ReloadLocal),
                        Err(e) => ctx.toast(e.to_string()),
                    }
                }
                !(close || button.is_some())
            }
            LibraryDialog::Repair { path, result } => {
                let result = result.lock().unwrap().clone();
                let (button, close) = frame(ui, id, t!("Repair Library"), false, |ui| {
                    s::dialog_text(ui, &t!("Repairing library folder “{path}”…", path = path.display()));
                    ui.add_space(12.0);
                    match &result {
                        None => _ = ui.vertical_centered(|ui| ui.add(egui::Spinner::new().size(32.0).color(s::BLUE))),
                        Some(Ok(n)) => {
                            s::dialog_text(ui, t!("Done|storage"));
                            s::dialog_text(ui, &t!("Repaired files and folders: {n}", n = n));
                        }
                        Some(Err(why)) => {
                            s::dialog_text(ui, t!("Failed|storage"));
                            s::dialog_text(ui, why);
                        }
                    }
                    s::dialog_buttons(ui, &[(t!("Close"), Look::Blue, result.is_some())])
                });
                let done = button.is_some() || close && result.is_some();
                if done {
                    ctx.act(Action::ReloadLocal);
                }
                !done
            }
        }
    }
}

/// The first thing that uses a game of this folder now.
fn in_use(ctx: &Ctx, path: &Path) -> Option<String> {
    let state = ctx.state;
    let busy = |id: AppId| state.playing == Some(id) || is_downloading(ctx, id) || state.moving.contains_key(&id) || state.backing_up.contains_key(&id);
    if let Some(game) = ctx.local.games.iter().find(|g| same_lib(&g.library, path) && busy(g.app_id)) {
        return Some(game.name.clone());
    }
    // A game is on its way there.
    let running = state.downloads.values().filter(|d| is_downloading(ctx, d.app_id) && d.install_dir.as_ref().is_some_and(|dir| dir.starts_with(path.join("steamapps"))));
    let queued = state.download_requests.iter().filter(|r| same_lib(&r.library, path));
    let moving = state.moving.iter().filter(|(_, p)| p.to.as_ref().is_some_and(|to| same_lib(to, path)));
    let coming = running.map(|d| d.app_id).chain(queued.map(|r| r.app_id)).chain(moving.map(|m| *m.0)).next();
    let name = |id| state.app_name(id).or_else(|| ctx.local.games.iter().find(|g| g.app_id == id).map(|g| g.name.as_str())).map_or_else(|| format!("App {id}"), String::from);
    coming.map(name).or_else(|| state.restoring.as_ref().map(|r| r.name.clone()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_is_in_use_while_a_game_is_on_its_way_there() {
        let (from, to) = (PathBuf::from("/in-use/from"), PathBuf::from("/in-use/to"));
        let game = InstalledGame {
            app_id: 7, name: "Game".into(), install_dir: from.join("steamapps/common/Game"), library: from.clone(), size_on_disk: 1, last_updated: None,
            last_update_bytes: None, last_played: None, playtime_minutes: None, state: model::InstallState::Installed,
        };
        let local = local::LocalState { games: vec![game], libraries: vec![from.clone(), to.clone()], ..Default::default() };
        let (theme, client) = (Theme::nevko(), client::Client::from_sender(tokio::sync::mpsc::unbounded_channel().0));
        let users = |events: Vec<client::Event>| {
            let mut state = client::State::default();
            events.iter().for_each(|e| state.apply(e));
            let (mut registry, mut actions) = (extensions::Registry::default(), Vec::new());
            let ctx = Ctx::new(&state, &local, &theme, 1.0, &client, &mut registry, &mut actions);
            [&from, &to].map(|folder| in_use(&ctx, folder))
        };
        assert_eq!(users(vec![]), [None, None]);
        let game = || Some("Game".to_owned());
        assert_eq!(users(vec![client::Event::MoveProgress { app_id: 7, to: to.clone(), done_bytes: 1, total_bytes: 2 }]), [game(), game()]);
        let waits = client::download::InstallRequest { app_id: 8, library: to.clone(), ..Default::default() };
        assert_eq!(users(vec![client::Event::DownloadQueue(vec![waits])]), [None, Some("App 8".into())]);
        let runs = model::DownloadStatus { app_id: 8, phase: model::DownloadPhase::Downloading, install_dir: Some(to.join("steamapps/common/Eight")), ..Default::default() };
        assert_eq!(users(vec![client::Event::Download(runs)]), [None, Some("App 8".into())]);
    }

    #[test]
    fn only_a_download_that_comes_next_holds_a_game_up() {
        let (local, theme, client) = (Default::default(), Theme::nevko(), client::Client::from_sender(tokio::sync::mpsc::unbounded_channel().0));
        let held = |waits, fetched| {
            let mut state = client::State::default();
            state.apply(&client::Event::DownloadQueue(vec![client::download::InstallRequest { app_id: 7, auto: true, waits, fetched: (fetched, 9), ..Default::default() }]));
            let (mut registry, mut actions) = (extensions::Registry::default(), Vec::new());
            let ctx = Ctx::new(&state, &local, &theme, 1.0, &client, &mut registry, &mut actions);
            (held_up(&ctx, 7).is_some(), no_copy(&ctx, 7).is_some())
        };
        assert_eq!(held(false, 0), (true, false));
        assert_eq!(held(true, 0), (false, false), "it waits for its hours");
        assert_eq!(held(true, 4), (false, true), "it can be moved, but a copy would have files of two builds");
    }

    #[test]
    fn a_job_that_leaves_without_a_result_has_failed() {
        let new = || Some(Job { at: Instant::now(), seen: false });
        assert_eq!(step(&mut None, None, || true), Step::Ask);
        assert_eq!(step(&mut None, Some(0.5), || false), Step::Work(0.5), "it was started in another dialog");
        let mut job = new();
        assert_eq!(step(&mut job, None, || false), Step::Work(0.0), "the engine has not answered yet");
        assert_eq!(step(&mut job, Some(0.5), || false), Step::Work(0.5));
        assert_eq!(step(&mut job, None, || false), Step::Failed);
        assert_eq!(step(&mut job, None, || true), Step::Done);
        assert_eq!(step(&mut new(), None, || true), Step::Done, "a small game is there before it was seen");
    }

    /// From the question to the end of a move.
    #[test]
    fn a_move_shows_where_it_is_in_one_dialog() {
        let top = std::env::temp_dir().join(format!("sir-move-{}", std::process::id()));
        let (from, to) = (top.join("from"), top.join("to"));
        for library in [&from, &to] {
            std::fs::create_dir_all(library.join("steamapps")).unwrap();
        }
        let record = |library: &Path| library.join("steamapps/appmanifest_7.acf");
        std::fs::write(record(&from), "").unwrap();
        let game = InstalledGame {
            app_id: 7, name: "Game".into(), install_dir: from.join("steamapps/common/Game"), library: from.clone(), size_on_disk: 1 << 20, last_updated: None,
            last_update_bytes: None, last_played: None, playtime_minutes: None, state: model::InstallState::Installed,
        };
        let egui = egui::Context::default();
        ui::install_fonts(&egui);
        let theme = Theme { widget_style: ui::WidgetStyle::Steam, ..Theme::nevko() };
        theme.apply(&egui);
        let local = local::LocalState { games: vec![game.clone()], libraries: vec![from.clone(), to.clone()], ..Default::default() };
        let mut state = client::State::default();
        let (sender, mut sent) = tokio::sync::mpsc::unbounded_channel();
        let client = client::Client::from_sender(sender);
        let mut dialog = StorageDialog::Move(MoveDialog { game, name: "Game".into(), libraries: vec![to.clone()], dest: Some(to.clone()), folders: Folders::default(), job: None, beside: None, saves: None });
        let mut frame = |state: &client::State, events: Vec<egui::Event>| {
            let mut shapes = Vec::new();
            for events in [vec![], events] {
                let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(1268.0, 1384.0))), predicted_dt: 0.25, events, ..Default::default() };
                let (mut registry, mut actions) = (extensions::Registry::default(), Vec::new());
                let mut out = egui.run_ui(input, |ui| {
                    let mut ctx = Ctx::new(state, &local, &theme, 1.0, &client, &mut registry, &mut actions);
                    assert_eq!(dialog.steam_show(ui, &theme, &mut ctx, "test"), Some(true));
                });
                out.textures_delta.clear();
                shapes = out.shapes;
            }
            let fills: Vec<(Rect, Color32)> = shapes.iter().filter_map(|s| if let egui::Shape::Rect(r) = &s.shape { Some((r.rect, r.fill)) } else { None }).collect();
            (crate::steam::settings_window::texts(&shapes), fills)
        };
        let at = |texts: &[(String, Rect)], text: &str| texts.iter().find(|t| t.0 == text).unwrap_or_else(|| panic!("no {text} in {:?}", texts.iter().map(|t| &t.0).collect::<Vec<_>>())).1.center();

        let (mut texts, fills) = frame(&state, vec![]);
        assert!(fills.iter().any(|f| f.0.size() == vec2(600.0, 42.0)), "the field with the folder");
        let notes = ["The saves and settings of the game move too.", "The new folder already has saves and settings of this game. Both stay where they are, and the game will use those in the new folder."];
        assert!(texts.iter().all(|t| !notes.contains(&t.0.as_str())), "a game without a prefix");
        for (library, note) in [&from, &to].into_iter().zip(notes) {
            std::fs::create_dir_all(library.join("steamapps/compatdata/7/pfx")).unwrap();
            texts = frame(&state, vec![]).0;
            at(&texts, note);
        }
        let button = at(&texts, "Move");
        let press = |pressed| egui::Event::PointerButton { pos: button, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
        for events in [vec![egui::Event::PointerMoved(button)], vec![press(true)], vec![press(false)]] {
            frame(&state, events);
        }
        assert!(matches!(sent.try_recv(), Ok(Command::MoveGame { dest_library, .. }) if dest_library == to));

        state.moving.insert(7, client::state::TransferProgress { done_bytes: 1, total_bytes: 2, to: Some(to.clone()) });
        let (texts, fills) = frame(&state, vec![]);
        at(&texts, "Moving content for “Game”…");
        assert!(fills.iter().any(|f| f.0.size() == vec2(300.0, 8.0) && f.1 == s::BLUE), "half of the bar");

        state.moving.clear();
        std::fs::rename(record(&from), record(&to)).unwrap();
        // What is there now would give another answer about the saves.
        std::fs::remove_dir_all(to.join("steamapps/compatdata")).unwrap();
        let (texts, _) = frame(&state, vec![]);
        at(&texts, "All content moved successfully");
        at(&texts, notes[1]);
        at(&texts, "Close");
        let _ = std::fs::remove_dir_all(&top);
    }

    #[test]
    fn a_folder_is_called_by_its_drive_unless_two_are_on_it() {
        let top = std::env::temp_dir();
        let (one, two) = (top.join("one"), top.join("two"));
        let root = Path::new("/none");
        assert_eq!(folder_name(root, &top, &[top.clone()]), volume(&top));
        // Folders that are not there have no drive, only a path.
        assert_eq!(folder_name(root, &one, &[one.clone(), two]), one.display().to_string());
    }
}
