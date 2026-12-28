//! The controller layout of a game, in a window of its own as in Steam: the
//! layout in use, the ones to choose from, and the editor, whose pages are in
//! `controller_editor.rs`. A child module of the library.
//!
//! Files of Steam and of games are only read. The first change makes a copy in
//! Aurora's own folder, and every change is written there at once, as Steam
//! saves what one edits.
//!
//! shortcut: one window, which goes over to the game that was asked for last,
//! like the properties. Steam opens one for each game.

use super::*;
use crate::steam::glyphs;
use crate::steam::settings_window::{self as window, Entry};
use crate::steam::web_style::count;
use client::{BindingChoice, BindingOrigin, Command, CommunityCursor, CommunityLayout, InputConfigReport, LayoutDocument, LayoutRequest, PadParts};
use egui::{Color32, CornerRadius, Id, Rect, Role, Vec2, ViewportId, WidgetInfo, pos2};
use ui::steam_style::{self as s, Look, hex};
use client::controller::layout::{ActivatorKind, Input, Layout as Compiled, Mode, Source};
use client::controller::{Output, key_name};

#[path = "controller_editor.rs"]
mod editor;
use editor::{Editor, Part};

/// Size of the window at first, and the smallest one.
const SIZE: [f32; 2] = [850.0, 722.0];
const SOFT: Color32 = hex(0xb8bcbf);

/// What the view remembers between frames.
#[derive(Default)]
pub(super) struct State {
    open: Option<Open>,
    asked: bool,
    seen: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
enum View {
    #[default]
    Current,
    Recommended,
    Mine,
    Templates,
    Community,
    Search,
    Edit(Part),
}

/// A layout that can be chosen.
#[derive(Clone)]
struct Item {
    choice: BindingChoice,
    origin: BindingOrigin,
    title: String,
    /// Who made it, or what it is.
    by: String,
    about: String,
    kind: String,
    /// The layout itself, when it is on this computer.
    doc: Option<Arc<LayoutDocument>>,
    votes: Option<(u32, u64)>,
}

#[derive(Default)]
struct Online {
    asked: bool,
    items: Vec<CommunityLayout>,
    next: Option<CommunityCursor>,
    list: Option<LayoutRequest>,
    error: Option<String>,
    fetching: Option<(LayoutRequest, u64)>,
}

struct Open {
    app: AppId,
    name: String,
    dir: std::path::PathBuf,
    view: View,
    report: Option<InputConfigReport>,
    /// The choice that `report` is about.
    choice: Option<BindingChoice>,
    request: Option<LayoutRequest>,
    items: Vec<Item>,
    /// A layout that is looked at before it is applied.
    preview: Option<Item>,
    /// The action set that the page shows.
    set: usize,
    /// What the connected controllers have, or everything while none is connected.
    parts: PadParts,
    online: Online,
    search: String,
    editor: Editor,
    delete: Option<Item>,
    /// The title and the description in the dialog that names a copy.
    export: Option<(String, String)>,
    details: bool,
    /// What had the keyboard before the dialog, and gets it back.
    focus: Option<Id>,
    next: u64,
}

fn window_id() -> ViewportId {
    ViewportId::from_hash_of("controller-layout-window")
}

/// Whether the page and the menu of a game lead here: like Steam, only while a controller is connected.
/// The properties of a game always do.
pub(super) fn offered() -> bool {
    connected().is_some()
}

/// What the connected controllers have, if there are any.
fn connected() -> Option<PadParts> {
    #[cfg(test)]
    return CONNECTED.get();
    #[cfg(not(test))]
    return Some(client::connected_pad_summary()).filter(|pads| pads.total > 0).map(|pads| pads.parts);
}

// What the tests see does not depend on the controllers of the computer they run on.
#[cfg(test)]
thread_local!(pub(super) static CONNECTED: std::cell::Cell<Option<PadParts>> = const { std::cell::Cell::new(None) });

fn account(ctx: &Ctx) -> u32 {
    (ctx.state.steam_id & 0xffff_ffff) as u32
}

impl State {
    pub(super) fn on_event(&mut self, event: &client::Event) {
        let Some(open) = &mut self.open else { return };
        match event {
            client::Event::InputConfigInspected { key, report } if open.request == Some(*key) => {
                open.request = None;
                // What was chosen or changed since the question is newer than the answer, which then only knows more layouts.
                let old = report.active_choice != client::app_binding(open.app) || matches!(report.active_choice, BindingChoice::Custom(_));
                let report = match &open.report {
                    Some(now) if old => InputConfigReport { available: report.available.clone(), ..now.clone() },
                    _ => report.clone(),
                };
                open.take(report);
            }
            client::Event::ControllerLayouts { key, result } if open.online.list == Some(*key) => {
                open.online.list = None;
                match result {
                    Ok(page) => {
                        open.online.error = None;
                        let new = page.items.iter().filter(|new| !open.online.items.iter().any(|old| old.id == new.id)).cloned().collect::<Vec<_>>();
                        open.online.items.extend(new);
                        // Steam sorts them by the time that people played with them. The public list counts the times.
                        open.online.items.sort_by_key(|layout| std::cmp::Reverse(layout.sessions));
                        open.online.next = page.next.clone();
                    }
                    Err(e) => open.online.error = Some(e.clone()),
                }
            }
            client::Event::ControllerLayoutDownloaded { key, result } if open.online.fetching.is_some_and(|(k, _)| k == *key) => {
                open.online.fetching = None;
                match result {
                    Ok(choice) => open.apply(choice.clone()),
                    Err(e) => open.online.error = Some(e.clone()),
                }
            }
            _ => {}
        }
    }
}

impl Library {
    /// Opens the window of a game's controller layout, or brings it to the front.
    pub(in crate::builtin::library) fn steam_layout_of(&mut self, app: AppId) {
        let state = &mut self.steam.layout;
        state.asked = true;
        if state.open.as_ref().is_none_or(|o| o.app != app) {
            state.open = Some(Open::new(app));
        }
    }

    /// Called on every frame, whatever page the main window shows.
    pub(in crate::builtin::library) fn steam_layout_window(&mut self, ui: &Ui, ctx: &mut Ctx) {
        let egui = ui.ctx().clone();
        let state = &mut self.steam.layout;
        let Some(open) = &mut state.open else {
            if std::mem::take(&mut state.seen) {
                window::closed(&egui, window_id());
            }
            return;
        };
        if open.name.is_empty() {
            let installed = ctx.local.games.iter().find(|g| g.app_id == open.app);
            open.name = ctx.state.app_name(open.app).map(String::from).or_else(|| installed.map(|g| g.name.clone())).unwrap_or_else(|| open.app.to_string());
            open.dir = installed.map(|g| g.install_dir.clone()).unwrap_or_default();
        }
        let title = t!("{game} Controller Settings", game = &open.name);
        if std::mem::take(&mut state.asked) && state.seen && window::raise(&egui, std::env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty()), window_id(), &title) {
            return;
        }
        let mut leave = false;
        let shown = window::window(&egui, window_id(), &title, SIZE, |ui| leave |= open.pages(ui, ctx));
        state.seen = shown && !leave;
        if !state.seen {
            state.open = None;
            window::closed(&egui, window_id());
        }
    }
}

impl Open {
    fn new(app: AppId) -> Self {
        Self {
            app,
            name: String::new(),
            dir: Default::default(),
            view: View::Current,
            report: None,
            choice: None,
            request: None,
            items: Vec::new(),
            preview: None,
            set: 0,
            parts: PadParts::ALL,
            online: Online::default(),
            search: String::new(),
            editor: Editor::default(),
            delete: None,
            export: None,
            details: false,
            focus: None,
            next: 0,
        }
    }

    fn request(&mut self, ctx: &Ctx) -> LayoutRequest {
        self.next += 1;
        // Another part of the app counts its requests too: this one starts far away from it.
        LayoutRequest { account: account(ctx), app_id: self.app, request_id: (1 << 40) + self.next }
    }

    /// Look at the files again when the choice changed.
    fn refresh(&mut self, ctx: &Ctx) {
        let choice = client::app_binding(self.app);
        if self.report.is_some() && self.choice.as_ref() == Some(&choice) {
            return;
        }
        self.choice = Some(choice);
        self.take(client::inspect_input_config_local(&ctx.local.steam_root, account(ctx), self.app, &self.dir));
        if online(ctx) {
            let key = self.request(ctx);
            self.request = Some(key);
            ctx.send(Command::InspectInputConfig { key, install_dir: self.dir.clone() });
        }
    }

    fn take(&mut self, mut report: InputConfigReport) {
        report.document = report.document.map(|doc| readable(doc, &report.active_choice));
        let before = std::mem::take(&mut self.items);
        self.items = report.available.iter().map(|option| {
            // Steam's templates are many files, and they stay as they are while the window is open.
            let known = before.iter().find(|i| i.origin == BindingOrigin::Template && i.choice == option.choice).and_then(|i| i.doc.clone());
            let doc = known.or_else(|| {
                let doc = option.path.as_deref().and_then(|p| client::read_layout(p).ok());
                let doc = doc.or_else(|| client::binding_document(&option.choice, std::path::Path::new(""), 0, self.app));
                doc.map(|doc| Arc::new(readable(doc, &option.choice)))
            });
            let title = doc.as_ref().and_then(|d| d.title()).map(String::from);
            Item {
                title: title.unwrap_or_else(|| match (&option.origin, option.workshop_id) {
                    (BindingOrigin::Official(_), _) => t!("Official Layout for {game}", game = &self.name),
                    (_, Some(id)) => t!("Workshop #{id}", id = id),
                    _ => option.label.clone(),
                }),
                by: origin_name(&option.origin).into(),
                about: doc.as_ref().and_then(|d| d.text("description")).unwrap_or_default().into(),
                kind: option.controller_type.clone(),
                choice: option.choice.clone(),
                origin: option.origin.clone(),
                doc,
                votes: None,
            }
        }).collect();
        let sets = report.document.as_ref().map_or(0, |d| Compiled::read(d).sets.len());
        self.set = self.set.min(sets.saturating_sub(1));
        self.report = Some(report);
    }

    fn apply(&mut self, choice: BindingChoice) {
        // A layout that is still on its way was asked for before this one.
        self.online.fetching = None;
        client::set_app_binding(self.app, choice);
        (self.choice, self.preview, self.view, self.set) = (None, None, View::Current, 0);
    }

    /// The chosen layout is not on this computer: what was found in its place is not shown for it.
    fn missing(&self) -> bool {
        self.report.as_ref().is_some_and(|r| r.missing)
    }

    fn document(&self) -> Option<&LayoutDocument> {
        self.report.as_ref().filter(|r| !r.missing)?.document.as_ref()
    }

    /// What the editor starts from: the layout in use, or that of a plain gamepad.
    fn draft(&self) -> LayoutDocument {
        self.document().cloned().unwrap_or_else(|| {
            readable(LayoutDocument::automatic(), &BindingChoice::Auto)
        })
    }

    /// Change the layout. The first change of a layout that is not the player's makes a copy that is.
    fn change(&mut self, ctx: &mut Ctx, edit: impl FnOnce(&mut LayoutDocument)) {
        self.online.fetching = None;
        let mut doc = self.draft();
        edit(&mut doc);
        let choice = client::app_binding(self.app);
        let saved = if let BindingChoice::Custom(id) = &choice {
            client::update_custom_layout(account(ctx), self.app, id, &doc).map(|()| choice.clone())
        } else {
            let from = match &choice {
                BindingChoice::Auto => self.report.as_ref().and_then(|r| r.active_workshop_id.map(BindingChoice::Workshop).or_else(|| r.active_path.clone().map(BindingChoice::LocalFile))),
                other => Some(other.clone()),
            };
            doc.set_text("progenitor", &from.as_ref().map(client::layout_address).unwrap_or_default(), 1024);
            if doc.title().is_none() {
                doc.set_title(&self.name);
            }
            client::save_custom_layout(account(ctx), self.app, &doc)
        };
        match saved {
            Ok(new) => {
                // The same choice again tells a running game about the new text.
                client::set_app_binding(self.app, new.clone());
                if new != choice {
                    self.choice = Some(new);
                    self.take(client::inspect_input_config_local(&ctx.local.steam_root, account(ctx), self.app, &self.dir));
                    return;
                }
                // Only this one changed. Reading all the others again would take a moment for each step of a slider.
                if let Some(item) = self.items.iter_mut().find(|i| i.choice == new) {
                    item.doc = Some(Arc::new(doc.clone()));
                }
                if let Some(report) = &mut self.report {
                    report.document = Some(doc);
                }
            }
            Err(e) => ctx.toast(t!("Could not save layout: {err}", err = e)),
        }
    }

    fn asks(&self) -> bool {
        self.delete.is_some() || self.export.is_some() || self.details || self.editor.asks()
    }

    /// The whole window. True when Escape closes it.
    fn pages(&mut self, ui: &mut Ui, ctx: &mut Ctx) -> bool {
        let (asked, focused) = (self.asks(), ui.memory(|m| m.focused()));
        let leave = self.list_and_page(ui, ctx);
        if self.asks() {
            if !asked {
                self.focus = focused;
            }
        } else if let Some(id) = self.focus {
            // egui takes the keyboard from all that is under a dialog, for one more frame after it.
            if ui.memory(|m| m.top_modal_layer().is_some()) {
                ui.ctx().request_repaint();
            } else {
                self.focus = None;
                ui.memory_mut(|m| m.request_focus(id));
            }
        }
        leave
    }

    fn list_and_page(&mut self, ui: &mut Ui, ctx: &mut Ctx) -> bool {
        self.refresh(ctx);
        self.parts = connected().unwrap_or(PadParts::ALL);
        if let View::Edit(part) = self.view {
            // Another choice or another controller can come while the page is open.
            if self.missing() {
                self.view = View::Current;
            } else if !self.shows(part) {
                self.view = View::Edit(Part::Buttons);
            }
        }
        let dialog = self.asks();
        let typing = ui.ctx().text_edit_focused();
        let escape = !dialog && !typing && !egui::Popup::is_any_open(ui.ctx()) && ui.input(|i| i.key_pressed(egui::Key::Escape));

        let editing = matches!(self.view, View::Edit(_));
        let names = if editing {
            Part::ALL.iter().filter(|part| self.shows(**part)).map(|part| (View::Edit(*part), part.name())).collect()
        } else {
            vec![
                (View::Current, t!("Current Button Layout")),
                (View::Recommended, t!("Recommended|layouts")),
                (View::Mine, t!("Your Layouts")),
                (View::Templates, t!("Templates|layout")),
                (View::Community, t!("Community Layouts")),
                (View::Search, t!("Search")),
            ]
        };
        let glyph = |view: &View| if let View::Edit(part) = view { Some(part.glyph()) } else { None };
        let mut list: Vec<Entry<View>> = names.iter().map(|(view, name)| Entry::Page(*view, *name, glyph(view))).collect();
        // The layout in use stands apart, and so do the action sets.
        list.insert(if editing { names.len() - 1 } else { 1 }, Entry::Line);
        let heading = if editing { self.document().and_then(|d| d.title()).unwrap_or(&self.name).to_owned() } else { self.name.clone() };
        if let Some(view) = window::list(ui, &heading, &list, self.view) {
            (self.view, self.preview) = (view, None);
        }
        let title = names.iter().find(|(view, _)| *view == self.view).map_or("", |(_, name)| *name);
        let back = match (&self.preview, self.view) {
            (Some(_), _) => Some(title),
            (None, View::Edit(_)) => Some(t!("Current Button Layout")),
            _ => None,
        };
        let heading = self.preview.as_ref().map_or(title, |item| item.title.as_str()).to_owned();
        let left = window::page(ui, &heading, back, |ui| {
            if self.preview.is_some() {
                self.preview_page(ui, ctx);
                return;
            }
            match self.view {
                View::Current => self.current_page(ui, ctx),
                View::Recommended => self.recommended_page(ui),
                View::Mine => self.my_page(ui, ctx),
                View::Templates => {
                    s::note(ui, t!("Layouts created by Valve and Aurora"));
                    self.list_of(ui, |o| *o == BindingOrigin::Template);
                }
                View::Community => self.community_page(ui, ctx),
                View::Search => self.search_page(ui, ctx),
                View::Edit(part) => self.edit_page(ui, ctx, part),
            }
        });
        if left || escape && (self.preview.is_some() || editing) {
            if self.preview.take().is_none() {
                self.view = View::Current;
            }
            return false;
        }
        self.dialogs(ui, ctx);
        escape
    }

    fn current(&self) -> Option<Item> {
        let report = self.report.as_ref()?;
        let choice = client::app_binding(self.app);
        let mut item = self.items.iter().find(|i| i.choice == choice || !report.missing && report.active_path.is_some() && matches!(&i.choice, BindingChoice::LocalFile(p) if Some(p) == report.active_path.as_ref())).cloned();
        if item.is_none() && report.missing {
            item = Some(Item {
                title: if let BindingChoice::Workshop(id) = choice { t!("Workshop #{id}", id = id) } else { self.name.clone() },
                by: String::new(),
                about: String::new(),
                kind: String::new(),
                origin: BindingOrigin::Official(0),
                doc: None,
                votes: None,
                choice,
            });
        } else if item.is_none() && let Some(doc) = &report.document {
            let by = if report.active_workshop_id.is_some() { t!("Official Layout for {game}", game = &self.name) } else { String::new() };
            item = Some(Item {
                title: doc.title().map(String::from).unwrap_or_else(|| self.name.clone()),
                about: doc.text("description").unwrap_or_default().into(),
                kind: report.active_controller_type.clone(),
                origin: BindingOrigin::Official(0),
                doc: Some(Arc::new(doc.clone())),
                votes: None,
                choice,
                by,
            });
        }
        item
    }

    fn current_page(&mut self, ui: &mut Ui, ctx: &mut Ctx) {
        let Some(item) = self.current() else {
            s::card(ui, |ui| {
                s::text(ui, t!("The game handles the controller itself"), 16.0, 20.0, Color32::WHITE);
                s::text(ui, t!("This game has no layout yet. Load one, or edit the buttons: the controller then starts as a plain gamepad."), 13.0, 18.0, s::TEXT_DIM);
            });
            self.current_buttons(ui, ctx, false);
            return;
        };
        layout_row(ui, &item, true, None);
        self.current_buttons(ui, ctx, !self.missing());
        if self.missing() {
            s::note(ui, t!("What it does is shown once it is on this computer."));
            return;
        }
        if let Some(doc) = item.doc.or_else(|| self.document().cloned().map(Arc::new)) {
            self.quick_settings(ui, ctx, &doc);
            contents(ui, &doc, &mut self.set);
        }
    }

    fn current_buttons(&mut self, ui: &mut Ui, ctx: &mut Ctx, some: bool) {
        s::gap(ui, 4.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            if ui.add_enabled_ui(!self.missing(), |ui| s::button(ui, t!("Edit Layout"), Look::Blue)).inner.clicked() {
                self.view = View::Edit(Part::Buttons);
            }
            if s::button(ui, t!("Load New Layout"), Look::Grey).clicked() {
                self.view = if self.items.iter().any(|i| recommended(&i.origin)) { View::Recommended } else { View::Templates };
            }
            let more = s::icon_button(ui, icons::GEAR, t!("Layout Options"), false, 0, 32.0);
            s::menu_under(&more, 4, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                let line = |ui: &mut Ui, on: bool, label: &str| ui.add_enabled_ui(on, |ui| s::menu_item(ui, label)).inner.clicked();
                let doc = self.document();
                let origin = doc.and_then(|d| client::layout_at(account(ctx), self.app, d.mappings().str("progenitor").unwrap_or_default()));
                let custom = matches!(client::app_binding(self.app), BindingChoice::Custom(_));
                if line(ui, some, t!("Export Layout")) {
                    self.export = doc.map(|d| (d.title().unwrap_or(&self.name).to_owned(), d.text("description").unwrap_or_default().to_owned()));
                    ui.close();
                }
                if line(ui, custom && origin.is_some(), t!("Revert Changes")) {
                    self.apply(origin.clone().unwrap_or_default());
                    ui.close();
                }
                if line(ui, client::app_binding(self.app) != BindingChoice::Auto, t!("Reset To Default|layout")) {
                    self.apply(BindingChoice::Auto);
                    ui.close();
                }
                if line(ui, some, t!("Layout Details")) {
                    self.details = true;
                    ui.close();
                }
                s::menu_line(ui);
                if line(ui, true, t!("Browse Aurora's layout folder")) {
                    let dir = client::managed_bindings_dir(account(ctx), self.app);
                    let _ = std::fs::create_dir_all(&dir);
                    local::open_folder(&dir);
                    ui.close();
                }
            });
        });
        s::gap(ui, 18.0);
    }

    fn recommended_page(&mut self, ui: &mut Ui) {
        if self.items.iter().any(|i| i.origin != BindingOrigin::Template && recommended(&i.origin)) {
            s::group_title(ui, t!("Official Layouts"));
            s::note(ui, t!("The game's developer recommends these layouts"));
            self.list_of(ui, recommended);
            return;
        }
        s::text(ui, t!("The developer of this game selected no layout. A template or a layout of the community fits best then."), 14.0, 20.0, s::TEXT_DIM);
        s::gap(ui, 12.0);
        self.list_of(ui, |o| *o == BindingOrigin::Template);
    }

    fn my_page(&mut self, ui: &mut Ui, ctx: &mut Ctx) {
        let mine = |o: &BindingOrigin| matches!(o, BindingOrigin::Custom | BindingOrigin::UserFile | BindingOrigin::UserWorkshop(_) | BindingOrigin::CustomFile);
        if s::setting(ui, t!("Layout from a file"), t!("A .vdf file that Steam or Aurora exported. It is read where it is."), |ui| s::card_button(ui, t!("Browse…"))).clicked()
            && let Some(path) = rfd::FileDialog::new().add_filter("Steam Input VDF", &["vdf"]).pick_file()
        {
            if client::read_layout(&path).is_ok() {
                self.apply(BindingChoice::LocalFile(path));
                return;
            }
            ctx.toast(t!("That file does not look like a Steam Input controller configuration."));
        }
        s::gap(ui, 6.0);
        self.list_of(ui, mine);
        s::group_title(ui, t!("From the community"));
        self.list_of(ui, |o| matches!(o, BindingOrigin::Community(_)));
    }

    fn community_page(&mut self, ui: &mut Ui, ctx: &mut Ctx) {
        if !std::mem::replace(&mut self.online.asked, true) {
            self.ask_community(ctx, None);
        }
        if let Some(error) = &self.online.error {
            s::text(ui, error, 14.0, 20.0, SOFT);
            s::gap(ui, 10.0);
        }
        let items = self.online.items.iter().map(|found| community_item(ctx, found)).collect();
        self.rows(ui, items);
        if self.online.list.is_some() {
            let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 60.0), Sense::hover());
            s::busy_ring(ui, row.center(), 12.0, 2.0);
        } else if self.online.items.is_empty() && self.online.error.is_none() {
            s::text(ui, t!("There are no layouts to show"), 14.0, 20.0, SOFT);
        } else if self.online.next.is_some() && s::button(ui, t!("Load more"), Look::Grey).clicked() {
            let next = self.online.next.take();
            self.ask_community(ctx, next);
        }
    }

    /// Rows to look at one of them.
    fn rows(&mut self, ui: &mut Ui, items: Vec<Item>) {
        let chosen = client::app_binding(self.app);
        for item in items {
            let busy = matches!(item.choice, BindingChoice::Community(id) if self.online.fetching.is_some_and(|(_, f)| f == id));
            if layout_row(ui, &item, item.choice == chosen, busy.then_some(t!("Downloading...|layout"))) && !busy {
                (self.preview, self.set) = (Some(item), 0);
            }
        }
    }

    /// All layouts that are known by now, those with the text in their title or description.
    fn search_page(&mut self, ui: &mut Ui, ctx: &mut Ctx) {
        if online(ctx) && !std::mem::replace(&mut self.online.asked, true) {
            self.ask_community(ctx, None);
        }
        s::input(ui, &mut self.search, t!("Search"), ui.available_width(), false);
        s::gap(ui, 12.0);
        let words = self.search.trim().to_lowercase();
        let new = |found: &&CommunityLayout| !self.items.iter().any(|i| i.choice == BindingChoice::Community(found.id));
        let community = self.online.items.iter().filter(new).map(|found| community_item(ctx, found));
        let found: Vec<Item> = self.items.iter().cloned().chain(community).filter(|i| [&i.title, &i.about].iter().any(|t| t.to_lowercase().contains(&words))).collect();
        if found.is_empty() {
            s::text(ui, t!("There are no layouts to show"), 14.0, 20.0, SOFT);
        }
        self.rows(ui, found);
    }

    fn ask_community(&mut self, ctx: &Ctx, cursor: Option<CommunityCursor>) {
        if !online(ctx) {
            self.online.error = Some(t!("Sign in and go online to browse Community Layouts.").into());
            self.online.asked = false;
            return;
        }
        let key = self.request(ctx);
        self.online.list = Some(key);
        ctx.send(Command::QueryControllerLayouts { key, cursor });
    }

    fn list_of(&mut self, ui: &mut Ui, wanted: impl Fn(&BindingOrigin) -> bool) {
        let list: Vec<Item> = self.items.iter().filter(|i| wanted(&i.origin)).cloned().collect();
        if list.is_empty() {
            s::text(ui, t!("There are no layouts to show"), 14.0, 20.0, SOFT);
            s::gap(ui, 10.0);
        }
        self.rows(ui, list);
    }

    fn preview_page(&mut self, ui: &mut Ui, ctx: &mut Ctx) {
        let Some(item) = self.preview.clone() else { return };
        layout_row(ui, &item, item.choice == client::app_binding(self.app), None);
        s::gap(ui, 4.0);
        let here = item.doc.is_some() || !matches!(item.choice, BindingChoice::Community(_));
        let busy = matches!(item.choice, BindingChoice::Community(id) if self.online.fetching.is_some_and(|(_, f)| f == id));
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            let label = if busy { t!("Downloading...|layout") } else { t!("Apply Layout") };
            if ui.add_enabled_ui(!busy, |ui| s::button(ui, label, Look::Blue)).inner.clicked() {
                match item.choice {
                    BindingChoice::Community(id) if !here => {
                        let key = self.request(ctx);
                        self.online.fetching = Some((key, id));
                        ctx.send(Command::DownloadControllerLayout { key, id });
                    }
                    _ => self.apply(item.choice.clone()),
                }
            }
            if matches!(item.origin, BindingOrigin::Custom) || matches!(item.origin, BindingOrigin::Community(_)) && item.doc.is_some() {
                if s::button(ui, t!("Delete Layout"), Look::Grey).clicked() {
                    self.delete = Some(item.clone());
                }
            }
        });
        s::gap(ui, 18.0);
        match &item.doc {
            Some(doc) => contents(ui, doc, &mut self.set),
            None => s::note(ui, t!("What it does is shown once it is on this computer.")),
        }
    }

    fn dialogs(&mut self, ui: &mut Ui, ctx: &mut Ctx) {
        if let Some(item) = self.delete.take() {
            let modal = w::modal(ui.ctx(), Id::unique("steam-layout-delete")).show(ui.ctx(), |ui| {
                ui.set_width(s::dialog_width(ui.ctx(), 460.0));
                s::dialog_title(ui, t!("Delete Layout"), true);
                s::dialog_text(ui, t!("Once deleted, this layout is gone for good. Continue?"));
                s::dialog_buttons(ui, &[(t!("Delete"), Look::Red, true), (t!("Cancel"), Look::Grey, true)])
            });
            match modal.inner {
                Some(0) => {
                    if let Err(e) = client::delete_layout(account(ctx), self.app, &item.choice) {
                        ctx.toast(t!("Could not delete the layout: {err}", err = e));
                    } else if client::app_binding(self.app) == item.choice {
                        self.apply(BindingChoice::Auto);
                    }
                    (self.preview, self.choice) = (None, None);
                }
                None if !modal.should_close() => self.delete = Some(item),
                _ => {}
            }
        }
        if let Some((mut title, mut about)) = self.export.take() {
            let modal = w::modal(ui.ctx(), Id::unique("steam-layout-export")).show(ui.ctx(), |ui| {
                ui.set_width(s::dialog_width(ui.ctx(), 500.0));
                s::dialog_title(ui, t!("Export Layout"), false);
                s::field(ui, t!("Layout Title"), &mut title, false);
                s::gap(ui, 12.0);
                s::field(ui, t!("Layout Description"), &mut about, false);
                let named = !title.trim().is_empty();
                s::dialog_buttons(ui, &[(t!("New Personal Save"), Look::Blue, named), (t!("Save as a file…"), Look::Grey, named), (t!("Cancel"), Look::Grey, true)])
            });
            let doc = self.document().cloned().map(|mut doc| {
                doc.set_title(&title);
                doc.set_text("description", &about, 2048);
                doc
            });
            match (modal.inner, doc) {
                (Some(0), Some(doc)) => match client::save_custom_layout(account(ctx), self.app, &doc) {
                    Ok(choice) => {
                        self.apply(choice);
                        ctx.toast(t!("Saved under Your Layouts."));
                    }
                    Err(e) => ctx.toast(t!("Could not save layout: {err}", err = e)),
                },
                (Some(1), Some(doc)) => {
                    let file = rfd::FileDialog::new().set_file_name(format!("{}.vdf", self.app)).add_filter("Steam Input VDF", &["vdf"]).save_file();
                    if let Some(path) = file {
                        match std::fs::write(&path, doc.write()) {
                            Ok(()) => ctx.toast(t!("Exported controller layout.")),
                            Err(e) => ctx.toast(t!("Could not export layout: {err}", err = e)),
                        }
                    }
                }
                (None, Some(_)) if !modal.should_close() => self.export = Some((title, about)),
                _ => {}
            }
        }
        if self.details {
            let item = self.current();
            let modal = w::modal(ui.ctx(), Id::unique("steam-layout-details")).show(ui.ctx(), |ui| {
                ui.set_width(s::dialog_width(ui.ctx(), 560.0));
                s::dialog_title(ui, t!("Layout Details"), false);
                s::dialog_body(ui, |ui| {
                    let Some(item) = &item else { return };
                    let report = self.report.as_ref();
                    let path = report.and_then(|r| r.active_path.as_ref()).map(|p| p.display().to_string());
                    let id = report.and_then(|r| r.active_workshop_id).map(|id| id.to_string());
                    let author = self.online.items.iter().find(|found| item.choice == BindingChoice::Community(found.id)).map(|found| ctx.state.persona(found.author).name);
                    for (name, value) in [
                        (t!("Title|layout"), &item.title), (t!("Author|layout"), &author.unwrap_or_default()), (t!("Origin|layout"), &item.by),
                        (t!("Description"), &item.about), (t!("Made for"), &kind_name(&item.kind)),
                    ] {
                        detail(ui, name, value);
                    }
                    detail(ui, t!("Layout ID"), &id.unwrap_or_default());
                    detail(ui, t!("File|layout"), &path.unwrap_or_default());
                    let unknown = self.document().map(Compiled::read).unwrap_or_default().unknown;
                    detail(ui, t!("Aurora does not carry out"), &unknown.into_iter().collect::<Vec<_>>().join(", "));
                });
                s::dialog_buttons(ui, &[(t!("Close"), Look::Grey, true)])
            });
            self.details = modal.inner.is_none() && !modal.should_close();
        }
    }
}

fn detail(ui: &mut Ui, name: &str, value: &str) {
    if !value.is_empty() {
        s::field_title(ui, name);
        s::text(ui, value, 14.0, 20.0, s::TEXT);
        s::gap(ui, 10.0);
    }
}

/// A layout as the page works with it: every binding in a group, its texts in the player's language.
fn readable(mut doc: LayoutDocument, choice: &BindingChoice) -> LayoutDocument {
    doc.modernize();
    doc.speak(i18n::language().steam_name());
    // Aurora's own templates name themselves in English only.
    if matches!(choice, BindingChoice::Template(client::TemplateChoice::BuiltIn(_))) && let Some(title) = doc.title().map(i18n::tr_dyn) {
        doc.set_title(&title);
    }
    doc
}

fn online(ctx: &Ctx) -> bool {
    ctx.state.phase == client::state::Phase::LoggedIn && ctx.state.link == client::Link::Online
}

fn community_item(ctx: &Ctx, found: &CommunityLayout) -> Item {
    Item {
        choice: BindingChoice::Community(found.id),
        origin: BindingOrigin::Community(found.id),
        title: if found.title.is_empty() { t!("Workshop #{id}", id = found.id) } else { found.title.clone() },
        by: ctx.state.persona(found.author).name,
        about: found.description.clone(),
        kind: found.controller_type.clone(),
        doc: None,
        votes: Some((found.votes_up, found.sessions)),
    }
}

fn recommended(origin: &BindingOrigin) -> bool {
    matches!(origin, BindingOrigin::Official(_) | BindingOrigin::GameFile)
}

fn origin_name(origin: &BindingOrigin) -> &'static str {
    match origin {
        BindingOrigin::UserFile | BindingOrigin::UserWorkshop(_) => t!("Chosen in Steam"),
        BindingOrigin::GameFile => t!("Comes with the game"),
        BindingOrigin::Official(_) => t!("Official Layouts"),
        BindingOrigin::CustomFile => t!("Layout from a file"),
        BindingOrigin::Template => t!("Template|layout"),
        BindingOrigin::Community(_) => t!("Community Layouts"),
        BindingOrigin::Custom => t!("Customized|layout"),
    }
}

/// What a layout was made for, from Steam's name of the controller.
fn kind_name(kind: &str) -> String {
    match kind {
        "controller_xboxone" => "Xbox One".into(),
        "controller_xbox360" => "Xbox 360".into(),
        "controller_xboxelite" => "Xbox Elite".into(),
        "controller_ps3" => "PlayStation 3".into(),
        "controller_ps4" => "DualShock 4".into(),
        "controller_ps5" => "DualSense".into(),
        "controller_ps5_edge" => "DualSense Edge".into(),
        "controller_switch_pro" => "Switch Pro".into(),
        "controller_neptune" => "Steam Deck".into(),
        "controller_steamcontroller_gordon" | "controller_triton" => "Steam Controller".into(),
        "controller_generic" => t!("Generic Controller").into(),
        other => other.strip_prefix("controller_").unwrap_or(other).replace('_', " "),
    }
}

fn wrapped(ui: &Ui, text: &str, size: f32, height: f32, color: Color32, width: f32, rows: usize) -> Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::simple(text.to_owned(), w::font(size), color, width);
    job.sections.iter_mut().for_each(|section| section.format.line_height = Some(height));
    job.wrap.max_rows = rows;
    ui.painter().layout_job(job)
}

/// A layout as the lists show it: who made it and how it is liked over its
/// title, its description under it. The one in use has a blue edge. True on a click.
fn layout_row(ui: &mut Ui, item: &Item, current: bool, busy: Option<&str>) -> bool {
    const PICTURE: f32 = 56.0;
    let width = ui.available_width() - 16.0 - PICTURE;
    let about = (!item.about.is_empty()).then(|| wrapped(ui, &item.about, 12.0, 16.0, SOFT, width, 3));
    let height = 8.0 + 16.0 + 23.0 + about.as_ref().map_or(0.0, |a| a.size().y) + 10.0;
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::click());
    resp.widget_info(|| WidgetInfo::selected(Role::ListItem, true, current, &item.title));
    s::gap(ui, 6.0);
    let p = ui.painter();
    p.rect_filled(rect, 2.0, s::CARD);
    if current || resp.hovered() {
        w::gradient(p, rect.with_max_x(rect.left() + rect.width() * 0.2), Color32::from_white_alpha(0x20), Color32::TRANSPARENT, true);
    }
    if current {
        p.rect_filled(rect.with_max_x(rect.left() + 2.0), CornerRadius::ZERO, s::BLUE);
    }
    glyphs::paint(ui, Rect::from_center_size(pos2(rect.left() + 8.0 + PICTURE / 2.0, rect.center().y), Vec2::splat(24.0)), glyphs::PAD, SOFT);
    let left = rect.left() + 8.0 + PICTURE;
    let top = rect.top() + 8.0;
    let mut meta: Vec<String> = [item.by.clone(), kind_name(&item.kind)].into_iter().filter(|m| !m.is_empty()).collect();
    if let Some((votes, sessions)) = item.votes {
        meta.push(t!("{n} likes", n = count(votes.into())));
        meta.push(t!("{n} uses", n = count(sessions)));
    }
    meta.extend(busy.map(String::from));
    let text = s::cut(p, &meta.join("   ·   "), w::font(12.0), s::TEXT_DIM, width);
    s::galley(p, pos2(left, top + 8.0), Align::Min, text, s::TEXT_DIM);
    let title = s::cut(p, &item.title, w::font(16.0), Color32::WHITE, width);
    s::galley(p, pos2(left, top + 16.0 + 11.0), Align::Min, title, Color32::WHITE);
    if let Some(about) = about {
        p.galley(pos2(left, top + 16.0 + 23.0), about, SOFT);
    }
    s::focus(ui, &resp, rect, 2.0);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

/// The buttons of a layout with what they do, one action set at a time.
fn contents(ui: &mut Ui, doc: &LayoutDocument, set: &mut usize) {
    let layout = Compiled::read(doc);
    *set = (*set).min(layout.sets.len().saturating_sub(1));
    editor::set_tabs(ui, &layout, set);
    for source in Source::ALL {
        let Some((_, at)) = layout.sets.get(*set).and_then(|now| now.active.iter().rfind(|(s, _)| *s == source)) else { continue };
        let Some(group) = layout.group_at(*at).map(|at| &layout.groups[at]) else { continue };
        let mut inputs: Vec<&Input> = group.inputs.iter().collect();
        inputs.sort_by_key(|input| editor::place_of(source, &group.mode, &input.name));
        let lines: Vec<(String, String)> = inputs.into_iter().filter_map(|input| {
            let what = commands_of(input, &layout);
            (!what.is_empty()).then(|| (editor::input_name(source, &group.mode, &input.name), what))
        }).collect();
        let pulled = match group.settings.number("output_trigger").filter(|_| group.mode == Mode::Trigger).map(|n| n as i32) {
            Some(1) => Some(editor::source_name(Source::LeftTrigger).to_owned()),
            Some(2) => Some(editor::source_name(Source::RightTrigger).to_owned()),
            _ => None,
        };
        let moved = || editor::does_something(&group.mode).then(|| editor::mode_name(&group.mode));
        let whole = group.actions.first().cloned().or(pulled).or_else(moved);
        if lines.is_empty() && whole.is_none() {
            continue;
        }
        s::group_title(ui, editor::source_name(source));
        s::card(ui, |ui| {
            if let Some(whole) = &whole {
                contents_line(ui, t!("Behavior|layout"), whole);
            }
            for (name, what) in &lines {
                contents_line(ui, name, what);
            }
        });
    }
}

fn contents_line(ui: &mut Ui, name: &str, what: &str) {
    let width = ui.available_width();
    let half = (width * 0.42).round();
    let what = wrapped(ui, what, 13.0, 18.0, s::TEXT, width - half, usize::MAX);
    let (row, resp) = ui.allocate_exact_size(vec2(width, what.size().y.max(18.0) + 6.0), Sense::hover());
    resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, name));
    let p = ui.painter();
    let name = s::cut(p, name, w::font(13.0), s::TEXT_DIM, half - 10.0);
    s::galley(p, pos2(row.left(), row.top() + 12.0), Align::Min, name, s::TEXT_DIM);
    p.galley(pos2(row.left() + half, row.top() + 3.0), what, s::TEXT);
}

/// All that an input does, as one text: "Jump, Long Press: Crouch".
fn commands_of(input: &Input, layout: &Compiled) -> String {
    let activators = input.activators.iter().filter_map(|act| {
        let commands: Vec<String> = act.bindings.iter().filter(|b| b.output != Output::Unassigned).map(|b| editor::binding_name(b, layout)).collect();
        let commands = if act.kind == ActivatorKind::Analog { editor::axis_name(act) } else { commands.join(" + ") };
        match act.kind {
            _ if commands.is_empty() => None,
            ActivatorKind::Full => Some(commands),
            kind => Some(editor::joined(editor::activator_name(kind), &commands)),
        }
    });
    activators.collect::<Vec<_>>().join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use client::{BuiltInTemplate, Control, TemplateChoice};
    use egui::{Event, PointerButton, Pos2, RawInput};

    /// The window of a game, as it paints in a viewport of its own.
    struct Bench {
        egui: egui::Context,
        theme: Theme,
        state: client::State,
        open: Open,
        time: f64,
        height: f32,
        sent: Vec<Command>,
        shapes: Vec<egui::epaint::ClippedShape>,
        left: bool,
    }

    impl Drop for Bench {
        fn drop(&mut self) {
            client::set_app_binding(self.open.app, BindingChoice::Auto);
            let _ = std::fs::remove_dir_all(client::managed_bindings_dir(0, self.open.app));
            // The last one takes the folder along.
            let _ = std::fs::remove_dir(client::managed_bindings_dir(0, 0).parent().unwrap());
        }
    }

    impl Bench {
        /// Each test has a game of its own: the choice of a layout is kept for the whole program.
        fn new(app: AppId, view: View) -> Self {
            client::store::TEST_DIR.get_or_init(|| std::env::temp_dir().join(format!("sir-layouts-{}", std::process::id())));
            let egui = egui::Context::default();
            egui_extras::install_image_loaders(&egui);
            ui::install_fonts(&egui);
            let theme = Theme { widget_style: ui::WidgetStyle::Steam, ..Theme::nevko() };
            theme.apply(&egui);
            let mut open = Open::new(app);
            (open.name, open.view) = ("Game".into(), view);
            let mut bench = Self { egui, theme, state: Default::default(), open, time: 0.0, height: 2000.0, sent: Vec::new(), shapes: Vec::new(), left: false };
            bench.settle();
            bench
        }

        fn settle(&mut self) {
            for _ in 0..6 {
                self.frame(vec![]);
            }
        }

        fn frame(&mut self, events: Vec<Event>) {
            self.time += 0.1;
            let screen = Rect::from_min_size(Pos2::ZERO, vec2(SIZE[0], self.height));
            let input = RawInput { screen_rect: Some(screen), time: Some(self.time), events, ..Default::default() };
            let (sender, mut sent) = tokio::sync::mpsc::unbounded_channel();
            let client = client::Client::from_sender(sender);
            let (mut registry, mut actions) = (extensions::Registry::default(), Vec::new());
            let local = local::LocalState::default();
            let Self { open, theme, state, left, .. } = self;
            let mut out = self.egui.clone().run_ui(input, |ui| {
                let mut ctx = Ctx::new(state, &local, theme, 1.0, &client, &mut registry, &mut actions);
                *left |= open.pages(ui, &mut ctx);
            });
            out.textures_delta.clear();
            self.shapes = out.shapes;
            let toasts: Vec<_> = actions.into_iter().filter_map(|a| if let extensions::Action::Toast(text) = a { Some(text) } else { None }).collect();
            assert!(toasts.is_empty(), "{toasts:?}");
            self.sent.extend(std::iter::from_fn(|| sent.try_recv().ok()));
        }

        fn click(&mut self, text: &str) {
            self.click_at(self.at(text));
        }

        /// The cog of the command that says this.
        fn cog(&mut self, text: &str) {
            self.click_at(pos2(795.0, self.at(text).y));
        }

        fn click_at(&mut self, at: Pos2) {
            let press = |pressed| Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Default::default() };
            for events in [vec![Event::PointerMoved(at)], vec![], vec![press(true)], vec![press(false)]] {
                self.frame(events);
            }
            self.settle();
        }

        fn key(&mut self, key: egui::Key) {
            let event = |pressed| Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Default::default() };
            self.frame(vec![event(true)]);
            self.frame(vec![event(false)]);
            self.settle();
        }

        fn escape(&mut self) {
            self.key(egui::Key::Escape);
        }

        /// The texts on the button that the keyboard is on.
        fn focused(&self) -> Vec<String> {
            let on = self.egui.memory(|m| m.focused()).and_then(|id| self.egui.read_response(id)).map(|r| r.rect);
            window::texts(&self.shapes).into_iter().filter(|t| on.is_some_and(|on| on.expand(2.0).contains(t.1.center()))).map(|t| t.0).collect()
        }

        /// The middle of the last text that says this: a dialog lies over the page.
        fn at(&self, text: &str) -> Pos2 {
            let texts = window::texts(&self.shapes);
            texts.iter().rfind(|t| t.0 == text).unwrap_or_else(|| panic!("no {text:?} in {:?}", texts.iter().map(|t| &t.0).collect::<Vec<_>>())).1.center()
        }

        /// The middle of the first text that says this: a button comes before the label of its row.
        fn first(&self, text: &str) -> Pos2 {
            window::texts(&self.shapes).into_iter().find(|t| t.0 == text).unwrap_or_else(|| panic!("no {text:?}")).1.center()
        }

        fn has(&self, text: &str) -> bool {
            window::texts(&self.shapes).iter().any(|t| t.0 == text)
        }

        fn layout(&self) -> Compiled {
            Compiled::read(self.open.document().expect("a layout"))
        }

        /// Let the window hear what came from the client.
        fn hear(&mut self, event: client::Event) {
            let mut state = State { open: Some(std::mem::replace(&mut self.open, Open::new(0))), ..Default::default() };
            state.on_event(&event);
            self.open = state.open.unwrap();
        }
    }

    /// A window with a layout of the player's own, on a page of the editor.
    fn editor(app: AppId, part: Part, doc: &LayoutDocument) -> Bench {
        let mut bench = Bench::new(app, View::Edit(part));
        client::set_app_binding(app, client::save_custom_layout(0, app, doc).unwrap());
        bench.settle();
        bench
    }

    /// A layout with one group on one source.
    fn single(source: &str, mode: &str, inputs: &str) -> LayoutDocument {
        LayoutDocument::parse(&format!(r#""controller_mappings" {{ "version" "3" "title" "T" "group" {{ "id" "0" "mode" "{mode}" "inputs" {{ {inputs} }} }}
            "preset" {{ "id" "0" "name" "Default" "group_source_bindings" {{ "0" "{source} active" }} }} }}"#)).unwrap()
    }

    const KEYBOARD: BindingChoice = BindingChoice::Template(TemplateChoice::BuiltIn(BuiltInTemplate::Keyboard));

    #[test]
    fn a_new_set_after_a_layer_is_a_copy_of_the_set_under_it() {
        let mut bench = Bench::new(4_000_000_109, View::Edit(Part::Sets));
        bench.click("Add Layer");
        bench.click("OK");
        bench.click("Add Action Set");
        // The name in the field is selected: what is typed takes its place.
        bench.frame(vec![Event::Text("Car".into())]);
        bench.click("OK");
        let sets = bench.layout().sets;
        assert_eq!(sets.iter().map(|s| (s.title.as_str(), s.layer)).collect::<Vec<_>>(), [("Default", false), ("Car", false), ("New Default layer", true)]);
        assert_eq!(sets[1].active.len(), sets[0].active.len());
        assert!(!sets[1].active.is_empty() && sets[2].active.is_empty());
    }

    #[test]
    fn a_set_goes_only_after_a_question() {
        let mut bench = Bench::new(4_000_000_110, View::Edit(Part::Sets));
        bench.click("Add Action Set");
        bench.click("OK");
        bench.click("Remove Set");
        assert!(bench.has("Remove Set: New set") && bench.has("Remove the set New set from the layout?"));
        bench.click("Cancel");
        assert_eq!(bench.layout().sets.len(), 2);
        bench.click("Remove Set");
        bench.click("Remove");
        assert_eq!(bench.layout().sets.iter().map(|s| s.title.as_str()).collect::<Vec<_>>(), ["Default"]);
        assert!(!bench.open.asks());
    }

    #[test]
    fn a_stick_that_works_in_another_way_keeps_the_players_click() {
        let mut bench = Bench::new(4_000_000_111, View::Edit(Part::Sticks));
        bench.click("Left Stick Click");
        bench.click("Keyboard");
        bench.click("C Key");
        // The list that says this, of the upper stick when both do.
        let change = |bench: &mut Bench, from: &str, to: &str| {
            bench.click_at(bench.first(from));
            bench.click(to);
        };
        change(&mut bench, "Joystick", "Joystick Mouse");
        assert_eq!(bench.open.document().unwrap().simple()[&Control::L3], [Output::Key(0x43)]);
        // A stick without a click of its own gets the usual one, also beside new directions.
        change(&mut bench, "Joystick", "Directional Pad");
        let simple = bench.open.document().unwrap().simple();
        assert_eq!((&simple[&Control::R3][..], &simple[&Control::RightStickUp][..]), (&[Output::Pad(Control::R3)][..], &[Output::Pad(Control::Up)][..]));

        // A layer that gives the stick something else asks the set under it.
        bench.open.view = View::Edit(Part::Sets);
        bench.settle();
        bench.click("Add Layer");
        bench.click("OK");
        bench.open.view = View::Edit(Part::Sticks);
        bench.settle();
        change(&mut bench, "From the action set", "Flick Stick");
        let layout = bench.layout();
        let click = &layout.groups[layout.sets[1].active[0].1].inputs[0];
        assert_eq!((click.name.as_str(), &click.activators[0].bindings[0].output), ("click", &Output::Key(0x43)));
    }

    #[test]
    fn another_name_leaves_the_command_as_it_is_written() {
        let doc = single("button_diamond", "four_buttons", r#""button_a" { "activators" { "Full_Press" { "bindings" { "binding" "key_press KEYPAD_ENTER, Go, ico.png #fff #000, " } } } }"#);
        let mut bench = editor(4_000_000_112, Part::Buttons, &doc);
        let command = |bench: &Bench| bench.layout().groups[0].inputs[0].activators[0].bindings[0].text.clone();
        for (old, typed, shown) in [("Go", None, "Go"), ("Go", Some("#1 weapon"), "1 weapon")] {
            bench.cog(old);
            bench.click("Rename command");
            bench.frame(typed.map(|name| Event::Text(name.into())).into_iter().collect());
            bench.click("OK");
            assert_eq!(command(&bench), format!("key_press KEYPAD_ENTER, {shown}, ico.png #fff #000, "));
            assert!(bench.has(shown));
        }
    }

    #[test]
    fn a_workshop_layout_that_is_not_here_shows_no_other_one() {
        let app = 4_000_000_113;
        let mut bench = Bench::new(app, View::Current);
        bench.open.dir = client::managed_bindings_dir(0, app).join("game");
        std::fs::create_dir_all(&bench.open.dir).unwrap();
        let doc = single("button_diamond", "four_buttons", r#""button_a" { "activators" { "Full_Press" { "bindings" { "binding" "key_press Z" } } } }"#);
        std::fs::write(bench.open.dir.join("controller_xboxone.vdf"), doc.write()).unwrap();
        bench.open.apply(BindingChoice::Auto);
        bench.settle();
        assert!(bench.has("Z Key"), "the file of the game");
        bench.open.apply(BindingChoice::Workshop(5));
        bench.settle();
        assert!(bench.has("Workshop #5") && bench.has("What it does is shown once it is on this computer.") && !bench.has("Z Key"));
        bench.click("Edit Layout");
        assert_eq!((bench.open.view, client::app_binding(app)), (View::Current, BindingChoice::Workshop(5)));
        // The answer brings it.
        let key = LayoutRequest { account: 0, app_id: app, request_id: 1 };
        bench.open.request = Some(key);
        let report = InputConfigReport { app_id: app, active_choice: BindingChoice::Workshop(5), active_workshop_id: Some(5), document: Some(doc), ..Default::default() };
        bench.hear(client::Event::InputConfigInspected { key, report });
        bench.settle();
        assert!(bench.has("Z Key"));
        bench.click("Edit Layout");
        assert_eq!(bench.open.view, View::Edit(Part::Buttons));
    }

    #[test]
    fn the_editor_leaves_out_what_no_connected_controller_has() {
        let mut bench = Bench::new(4_000_000_114, View::Edit(Part::Pads));
        let rows = ["Trackpads", "Gyro", "Left Grip", "Upper Right Grip", "Capture Button"];
        let seen = |bench: &mut Bench| {
            bench.open.view = View::Edit(Part::Buttons);
            bench.settle();
            rows.map(|row| bench.has(row))
        };
        assert!(bench.has("Left Trackpad Behavior") && seen(&mut bench) == [true; 5], "no controller: everything");
        CONNECTED.set(Some(PadParts { gyro: true, grips: 0b1000, ..Default::default() }));
        assert_eq!(seen(&mut bench), [false, true, true, false, false]);
        CONNECTED.set(Some(PadParts::default()));
        bench.open.view = View::Edit(Part::Gyro);
        bench.settle();
        assert_eq!(bench.open.view, View::Edit(Part::Buttons), "the page of a controller that was taken away");
        assert!(!bench.has("Back Buttons") && bench.has("Menu Buttons"));
        bench.open.apply(BindingChoice::Template(TemplateChoice::BuiltIn(BuiltInTemplate::Precision)));
        bench.settle();
        assert!(bench.has("Right Joystick Sensitivity") && !bench.has("Gyro ° Sensitivity"));
        CONNECTED.set(None);
        bench.settle();
        assert!(bench.has("Gyro ° Sensitivity"));
    }

    #[test]
    fn an_analog_press_moves_what_it_says() {
        use client::controller::engine::{Engine, Pad, Rest};
        let doc = single("right_trigger", "trigger", r#""edge" { "activators" { "Full_Press" { "bindings" { "binding" "xinput_button A" } } } }"#);
        let mut bench = editor(4_000_000_115, Part::Triggers, &doc);
        bench.cog("A Button");
        bench.click("Settings");
        bench.click("Regular Press");
        bench.click("Analog");
        assert!(bench.has("Output Axis"));
        bench.click("Close");
        assert_eq!(window::texts(&bench.shapes).iter().filter(|t| t.0 == "Left Trigger").count(), 2, "the title and the button of the command");
        let mut engine = Engine::new(Arc::new(bench.layout()), Rest::default());
        let pad = engine.step(Default::default(), &Pad { triggers: [0.0, 0.6], ..Default::default() }).pad;
        assert_eq!((pad.buttons, pad.triggers), (0, [0.6, 0.0]));
        bench.escape();
        assert!(bench.has("Analog: Left Trigger"), "the page of the layout in use says the same");
    }

    #[test]
    fn a_mode_shift_leaves_the_page_with_its_button() {
        let mut bench = Bench::new(4_000_000_116, View::Edit(Part::Buttons));
        bench.click_at(bench.first("Left Bumper"));
        bench.click("Action Sets");
        // Only what there is to choose from: no row for layers, and a word in every list.
        assert!(bench.has("Change Action Set: Default"));
        assert_eq!(window::texts(&bench.shapes).iter().filter(|t| t.0 == "Choose…").count(), 7);
        // The first of them is that of the right joystick.
        bench.click_at(bench.first("Choose…"));
        bench.click("Joystick Mouse");
        let command = window::texts(&bench.shapes).into_iter().map(|t| t.0).find(|t| t.starts_with("Mode Shift: Right Joystick (")).expect("the command");
        bench.click("Joysticks");
        assert!(bench.has("MODE SHIFT - RIGHT JOYSTICK") || bench.has("Mode Shift - Right Joystick"));
        let groups = bench.layout().groups.len();
        bench.click("Buttons");
        bench.cog(&command);
        bench.click("Remove this command");
        bench.click("Joysticks");
        assert!(!window::texts(&bench.shapes).iter().any(|t| t.0.to_lowercase().contains("mode shift")));
        assert_eq!(bench.layout().groups.len(), groups - 1);
    }

    #[test]
    fn a_download_that_comes_late_does_not_take_the_place_of_a_later_choice() {
        let mut bench = Bench::new(4_000_000_117, View::Current);
        let key = LayoutRequest { account: 0, app_id: bench.open.app, request_id: 9 };
        let late = |bench: &mut Bench| {
            bench.hear(client::Event::ControllerLayoutDownloaded { key, result: Ok(BindingChoice::Community(77)) });
            client::app_binding(bench.open.app)
        };
        bench.open.online.fetching = Some((key, 77));
        bench.open.apply(KEYBOARD);
        assert_eq!(late(&mut bench), KEYBOARD);
        bench.open.online.fetching = Some((key, 77));
        bench.open.view = View::Edit(Part::Buttons);
        bench.settle();
        bench.click("Space Key");
        bench.click("Tab Key");
        assert!(matches!(late(&mut bench), BindingChoice::Custom(_)));
        bench.open.online.fetching = Some((key, 77));
        assert_eq!(late(&mut bench), BindingChoice::Community(77));
    }

    #[test]
    fn a_new_behavior_leaves_the_page_where_it_is() {
        let mut bench = Bench::new(4_000_000_118, View::Edit(Part::Sticks));
        bench.open.apply(BindingChoice::Template(TemplateChoice::BuiltIn(BuiltInTemplate::Gamepad)));
        bench.open.view = View::Edit(Part::Sticks);
        bench.height = 500.0;
        bench.settle();
        let wheel = Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: vec2(0.0, -5000.0), modifiers: Default::default(), phase: egui::TouchPhase::Move, source: egui::MouseWheelSource::Trackpad };
        bench.frame(vec![Event::PointerMoved(pos2(500.0, 400.0)), wheel]);
        (0..5).for_each(|_| bench.settle());
        let title = |bench: &Bench| bench.at("Right Joystick Behavior").y;
        let before = title(&bench);
        assert!(before < 350.0, "scrolled down: {before}");
        // The list of the right stick scrolls, that of the left one has room for all.
        for list in [bench.at("Joystick"), bench.first("Joystick")] {
            bench.click_at(list);
            assert_eq!(title(&bench), before, "the list opens");
            bench.click("Joystick Mouse");
            assert_eq!(title(&bench), before, "and the stick is a mouse");
        }
        let simple = bench.open.document().unwrap().simple();
        assert_eq!([&simple[&Control::LeftStick], &simple[&Control::RightStick]], [&[Output::MouseMove]; 2]);
    }

    #[test]
    fn a_new_entry_of_a_menu_has_a_name_to_show_over_the_game() {
        let mut bench = editor(4_000_000_119, Part::Sticks, &single("joystick", "radial_menu", ""));
        bench.click("Add Virtual Menu Entry");
        bench.click("System");
        bench.click("Take Screenshot");
        let binding = bench.layout().groups[0].inputs[0].activators[0].bindings[0].clone();
        assert_eq!((binding.output, binding.label.as_str()), (Output::Screenshot, "Take Screenshot"));
    }

    #[test]
    fn the_details_name_the_origin_and_no_author_who_is_none() {
        let mut bench = Bench::new(4_000_000_120, View::Current);
        bench.open.apply(KEYBOARD);
        bench.open.details = true;
        bench.settle();
        let below = |bench: &Bench, title: &str| {
            let texts = window::texts(&bench.shapes);
            let at = texts.iter().rposition(|t| t.0.eq_ignore_ascii_case(title))?;
            Some(texts[at + 1].0.clone())
        };
        assert_eq!((below(&bench, "Origin"), below(&bench, "Author")), (Some("Template".into()), None));
    }

    #[test]
    fn a_template_is_looked_at_and_then_applied() {
        let mut bench = Bench::new(4_000_000_101, View::Current);
        assert!(bench.has("The game handles the controller itself"));
        bench.click("Load New Layout");
        assert_eq!(bench.open.view, View::Templates);
        bench.click("Keyboard (WASD) & Mouse");
        assert!(bench.has("Space Key") && bench.has("A Button"), "what the layout does");
        assert_eq!(client::app_binding(bench.open.app), BindingChoice::Auto, "only looked at");
        bench.click("Apply Layout");
        assert_eq!(client::app_binding(bench.open.app), BindingChoice::Template(TemplateChoice::BuiltIn(BuiltInTemplate::Keyboard)));
        assert_eq!(bench.open.view, View::Current);
        assert!(bench.has("Keyboard (WASD) & Mouse"));
    }

    #[test]
    fn the_first_change_makes_a_copy_that_can_go_back() {
        let mut bench = Bench::new(4_000_000_102, View::Current);
        let template = BindingChoice::Template(TemplateChoice::BuiltIn(BuiltInTemplate::Keyboard));
        client::set_app_binding(bench.open.app, template.clone());
        bench.settle();
        bench.click("Edit Layout");
        assert!(bench.has("Face Buttons") && bench.has("Bumpers"));
        bench.click("Space Key");
        assert!(bench.has("Select a command for A Button"));
        bench.click("Tab Key");
        let choice = client::app_binding(bench.open.app);
        assert!(matches!(choice, BindingChoice::Custom(_)), "{choice:?}");
        assert_eq!(bench.open.document().unwrap().simple()[&Control::A], [Output::Key(0x09)]);
        // The next change goes into the same file.
        bench.click("R Key");
        bench.click("Gamepad");
        bench.click("Left Trigger");
        assert_eq!(client::app_binding(bench.open.app), choice);
        let doc = client::binding_document(&choice, std::path::Path::new(""), 0, bench.open.app).unwrap();
        assert_eq!(doc.simple()[&Control::X], [Output::Pad(Control::LT)]);
        assert_eq!(client::layout_at(0, bench.open.app, doc.mappings().str("progenitor").unwrap()), Some(template));
    }

    #[test]
    fn a_late_answer_does_not_undo_a_change() {
        let mut bench = Bench::new(4_000_000_105, View::Edit(Part::Buttons));
        let late = bench.open.report.clone().unwrap();
        let key = LayoutRequest { account: 0, app_id: bench.open.app, request_id: 1 };
        bench.click("Start");
        bench.click("Right Trigger");
        let changed = bench.open.document().unwrap().simple();
        bench.open.request = Some(key);
        let mut state = State { open: Some(std::mem::replace(&mut bench.open, Open::new(key.app_id))), ..Default::default() };
        state.on_event(&client::Event::InputConfigInspected { key, report: late });
        bench.open = state.open.unwrap();
        assert!(changed.values().any(|v| *v == [Output::Pad(Control::RT)]) && bench.open.document().unwrap().simple() == changed);
    }

    #[test]
    fn the_keyboard_goes_back_to_the_command_after_its_dialog() {
        let mut bench = Bench::new(4_000_000_106, View::Edit(Part::Buttons));
        bench.open.apply(BindingChoice::Template(TemplateChoice::BuiltIn(BuiltInTemplate::Keyboard)));
        bench.open.view = View::Edit(Part::Buttons);
        bench.settle();
        for _ in 0..30 {
            bench.key(egui::Key::Tab);
            if bench.focused() == ["Space Key"] {
                break;
            }
        }
        assert_eq!(bench.focused(), ["Space Key"]);
        bench.key(egui::Key::Enter);
        assert!(bench.open.editor.asks());
        bench.key(egui::Key::Tab);
        assert_ne!(bench.focused(), ["Space Key"], "the dialog has the keyboard");
        bench.escape();
        assert!(!bench.open.editor.asks() && !bench.left);
        assert_eq!(bench.focused(), ["Space Key"]);
        bench.key(egui::Key::Tab);
        assert!(!bench.focused().is_empty() && bench.focused() != ["Space Key"], "and it goes on from there: {:?}", bench.focused());
    }

    #[test]
    fn the_number_over_a_slider_moves_with_it_and_the_file_waits() {
        let mut bench = Bench::new(4_000_000_107, View::Current);
        let template = BindingChoice::Template(TemplateChoice::BuiltIn(BuiltInTemplate::Keyboard));
        bench.open.apply(template.clone());
        bench.settle();
        let row = bench.at("Right Joystick Sensitivity").y;
        let number = |bench: &Bench| window::texts(&bench.shapes).into_iter().find(|t| t.0.ends_with(" %") && (t.1.center().y - row).abs() < 6.0).expect("a number").0;
        assert_eq!(number(&bench), "100 %");
        // The grip stands at a quarter of the way: 100 of 400.
        let grip = Pos2::new(383.0, row + 31.0);
        let press = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Default::default() };
        bench.frame(vec![Event::PointerMoved(grip)]);
        bench.frame(vec![press(grip, true)]);
        let mut seen = vec![number(&bench)];
        for x in [500.0, 700.0] {
            bench.frame(vec![Event::PointerMoved(Pos2::new(x, grip.y))]);
            bench.frame(vec![]);
            seen.push(number(&bench));
        }
        assert!(seen[0] != seen[1] && seen[1] != seen[2], "{seen:?}");
        assert_eq!(client::app_binding(bench.open.app), template, "nothing is written while the button is down");
        bench.frame(vec![press(Pos2::new(700.0, grip.y), false)]);
        bench.settle();
        assert_eq!(number(&bench), seen[2]);
        assert!(matches!(client::app_binding(bench.open.app), BindingChoice::Custom(_)));
    }

    #[test]
    fn the_summary_has_the_triggers_and_one_order_for_all_parts() {
        let mut bench = Bench::new(4_000_000_108, View::Current);
        bench.open.apply(BindingChoice::Template(TemplateChoice::BuiltIn(BuiltInTemplate::Gamepad)));
        bench.settle();
        let texts = |bench: &Bench| window::texts(&bench.shapes).into_iter().map(|t| t.0).collect::<Vec<_>>();
        let page = texts(&bench);
        assert_eq!(page.iter().filter(|t| *t == "Left Trigger").count(), 2, "the title and what it does: {page:?}");
        assert_eq!(page.iter().filter(|t| *t == "Right Trigger").count(), 2);
        bench.open.apply(BindingChoice::Template(TemplateChoice::BuiltIn(BuiltInTemplate::Keyboard)));
        bench.settle();
        let page = texts(&bench);
        let ways: Vec<_> = page.iter().filter(|t| ["Up", "Down", "Left", "Right"].contains(&t.as_str())).map(String::as_str).collect();
        assert_eq!(ways, ["Up", "Down", "Left", "Right", "Up", "Down", "Left", "Right"]);
    }

    #[test]
    fn escape_goes_back_one_step_at_a_time() {
        let mut bench = Bench::new(4_000_000_103, View::Templates);
        bench.click("Gamepad");
        assert!(bench.open.preview.is_some());
        bench.escape();
        assert!(bench.open.preview.is_none() && !bench.left);
        bench.escape();
        assert!(bench.left, "nothing is left to go back to");
    }

    #[test]
    fn the_layouts_of_the_community_come_from_the_public_list() {
        let mut bench = Bench::new(4_000_000_104, View::Community);
        assert!(bench.has("Sign in and go online to browse Community Layouts."));
        assert!(!bench.sent.iter().any(|c| matches!(c, Command::QueryControllerLayouts { .. })));
        (bench.state.phase, bench.state.link) = (client::state::Phase::LoggedIn, client::Link::Online);
        bench.open.online.error = None;
        bench.settle();
        let key = bench.sent.iter().find_map(|c| if let Command::QueryControllerLayouts { key, .. } = c { Some(*key) } else { None }).expect("the list is asked for");
        let found = CommunityLayout { id: 7, author: 1, title: "Gyro aiming".into(), description: "About it".into(), controller_type: "controller_ps5".into(), votes_up: 12, votes_down: 1, sessions: 90 };
        let mut state = State { open: Some(std::mem::replace(&mut bench.open, Open::new(4_000_000_104))), ..Default::default() };
        state.on_event(&client::Event::ControllerLayouts { key, result: Ok(client::CommunityPage { items: vec![found], next: None }) });
        bench.open = state.open.unwrap();
        bench.settle();
        // The search looks through all that is known.
        bench.click("Search");
        assert!(bench.has("Gyro aiming") && bench.has("Gamepad"));
        bench.open.search = "ABOUT it".into();
        bench.settle();
        assert!(!bench.has("Gamepad"), "a template says nothing of the kind");
        bench.click("Gyro aiming");
        bench.click("Apply Layout");
        assert!(bench.sent.iter().any(|c| matches!(c, Command::DownloadControllerLayout { id: 7, .. })));
        assert!(bench.has("Downloading..."));
    }
}
