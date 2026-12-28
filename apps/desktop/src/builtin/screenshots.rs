//! Desktop Screenshots Manager (`View -> Screenshots`).
//!
//! Shows the screenshots of this computer, Aurora's own and those in Steam's
//! `userdata/*/760/remote/*/screenshots` folders, and shares them on Steam. The
//! Steam interface has a window for them (`steam/screenshots.rs`), with the ones
//! on the profile too, and with what Steam recorded. The files are read and
//! changed by [`client::screenshots`] and [`client::recordings`].

use client::screenshots::{Online, Request, Response, cloud_name};
use client::{Command, Event};
use egui::{Align, Color32, CornerRadius, Layout, Margin, Rect, Sense, Stroke, Ui, vec2};
use extensions::{Ctx, Extension, Manifest, PageSpec};
use i18n::t;
use local::screenshots::{Note, Shot, Visibility};
use model::AppId;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use ui::{icons, widgets as w};

#[path = "../steam/screenshots.rs"]
pub mod steam;

use steam::recordings::{self, Tape};

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum ShotSort {
    #[default]
    Newest,
    Oldest,
    Name,
}

/// A screenshot: on this computer, on the profile, or both. Or a recording.
#[derive(Clone, Default)]
struct Item {
    shot: Option<Shot>,
    online: Option<Online>,
    tape: Option<Tape>,
}

impl Item {
    /// Tells the items apart, also after one of them was uploaded.
    fn key(&self) -> String {
        if let Some(tape) = &self.tape {
            return tape.key();
        }
        match (&self.shot, &self.online) {
            (Some(shot), _) => shot.path.display().to_string(),
            (None, Some(online)) => format!("online:{}", online.file.id),
            (None, None) => String::new(),
        }
    }

    fn game(&self) -> u64 {
        if let Some(tape) = &self.tape {
            return tape.r.game;
        }
        self.shot.as_ref().map(|s| s.game).or_else(|| self.online.as_ref().map(|o| o.file.app_id.into())).unwrap_or(0)
    }

    fn created(&self) -> u64 {
        if let Some(tape) = &self.tape {
            return tape.created();
        }
        self.shot.as_ref().map(|s| s.created).or_else(|| self.online.as_ref().map(|o| o.file.created)).unwrap_or(0)
    }

    fn uploaded(&self) -> bool {
        self.online.is_some() || self.shot.as_ref().is_some_and(Shot::uploaded)
    }

    fn bytes(&self) -> u64 {
        if let Some(tape) = &self.tape {
            return tape.r.bytes;
        }
        self.shot.as_ref().map(|s| s.bytes).or_else(|| self.online.as_ref().map(|o| o.file.size)).unwrap_or(0)
    }

    /// The address to draw it with, `wide` pixels wide.
    fn drawn(&self, wide: f32) -> String {
        // The small copies that Steam and Aurora make are 200 pixels wide.
        match self.shot.as_ref().and_then(|s| s.thumbnail.as_ref()).filter(|_| wide <= 200.0) {
            Some(small) => crate::local_art::picture(small),
            None => self.picture(),
        }
    }

    /// The address of the whole picture.
    fn picture(&self) -> String {
        let online = |o: &Online| o.file.image.clone().or_else(|| o.file.preview.clone());
        self.shot.as_ref().map(|s| crate::local_art::picture(&s.path)).or_else(|| online(self.online.as_ref()?)).unwrap_or_default()
    }

    /// Its number as a page of the Steam Community.
    fn page(&self) -> Option<u64> {
        self.online.as_ref().map(|o| o.file.id).or_else(|| self.shot.as_ref()?.note.published)
    }

    /// Whether it takes part in a choice, and can be deleted. What can't be read
    /// is left alone. So is a single evening out of a background recording: its
    /// entry would stay in the list that Steam keeps.
    fn can_choose(&self) -> bool {
        self.tape.as_ref().is_none_or(|t| t.session.is_none() && !t.r.sessions.is_empty())
    }

    /// Whether it can go to the profile: Steam's games only.
    fn can_share(&self) -> bool {
        self.shot.as_ref().is_some_and(|s| s.app().is_some()) && !self.uploaded()
    }

    fn delete(&self, steam_root: &Path) -> Request {
        let note = self.shot.as_ref().map(|s| &s.note);
        Request::Delete {
            steam_root: steam_root.to_path_buf(),
            published: self.page(),
            handle: note.and_then(|n| n.handle).or_else(|| self.online.as_ref().map(|o| o.handle)),
            shot: self.shot.clone().map(Box::new),
        }
    }
}

/// The screenshots of this computer and of the profile in one list, the newest
/// first. One that is in both is one item.
/// Which one belongs to which is what [`Online::is`] says, for thousands of them.
fn merge(shots: &[Shot], online: &[Online], game: Option<u64>) -> Vec<Item> {
    let mut left: Vec<Option<&Online>> = online.iter().map(Some).collect();
    let pages: HashMap<u64, usize> = online.iter().enumerate().map(|(at, o)| (o.file.id, at)).collect();
    let handles: HashMap<u64, usize> = online.iter().enumerate().map(|(at, o)| (o.handle, at)).collect();
    let names: HashMap<&str, usize> = online.iter().enumerate().map(|(at, o)| (o.name.as_str(), at)).collect();
    let mut out: Vec<Item> = shots
        .iter()
        .filter(|s| game.is_none_or(|g| s.game == g))
        .map(|shot| {
            let (page, handle) = (shot.note.published.and_then(|id| pages.get(&id)), shot.note.handle.and_then(|id| handles.get(&id)));
            let at = page.or(handle).or_else(|| names.get(cloud_name(shot).as_str()));
            let online = at.and_then(|at| left[*at].take()).cloned();
            Item { shot: Some(shot.clone()), online, tape: None }
        })
        .collect();
    out.extend(left.into_iter().flatten().map(|o| Item { online: Some(o.clone()), ..Default::default() }));
    // Stable: what has the same time stays as it came.
    out.sort_by_key(|i| std::cmp::Reverse(i.created()));
    out
}

/// What was read so far of the profile, for one game or for all.
#[derive(Default)]
struct Profile {
    items: Vec<Online>,
    total: u64,
    /// The last page that has arrived.
    page: u32,
    /// The first page is due once more: something may have changed.
    again: bool,
    waiting: bool,
    failed: bool,
}

impl Profile {
    /// Whether there are pages that weren't read.
    fn more(&self) -> bool {
        u64::from(self.page) * PER_PAGE < self.total && (self.items.len() as u64) < self.total
    }

    /// A page has arrived. When it is the first one once more, the older
    /// pictures stay: the player may be looking at one.
    fn arrived(&mut self, page: u32, new: &client::screenshots::Page) {
        self.total = new.total;
        let known: HashSet<u64> = new.items.iter().map(|o| o.file.id).collect();
        self.items.retain(|o| !known.contains(&o.file.id));
        if page > 1 {
            self.items.extend(new.items.iter().cloned());
            self.page = page;
            return;
        }
        // What isn't older than this page and not in it either was deleted.
        let oldest = new.items.iter().map(|o| o.file.created).min().filter(|_| new.total > PER_PAGE);
        self.items.retain(|o| oldest.is_some_and(|t| o.file.created <= t));
        self.items.splice(..0, new.items.iter().cloned());
        self.again = false;
        self.count();
    }

    /// The pages that the pictures known by now are for sure. A page that is
    /// read twice does no harm, one that is left out would.
    fn count(&mut self) {
        self.page = ((self.items.len() as u64 / PER_PAGE) as u32).max(1);
    }
}

/// How many pictures Steam puts on a page of the profile.
const PER_PAGE: u64 = 50;

/// The question before screenshots go to the profile, and their way there.
#[derive(Default)]
struct Share {
    shots: Vec<Shot>,
    /// How many of the chosen ones are there already.
    skipped: usize,
    /// Its visibility is the one of the last time, and the first time "only me".
    note: Note,
    /// The one that is on its way; as many as there are when all are done.
    at: Option<usize>,
    failed: usize,
    /// Why the last one failed.
    error: Option<String>,
}

impl Share {
    fn new(items: &[Item], visibility: Visibility) -> Self {
        let shots: Vec<Shot> = items.iter().filter(|i| i.can_share()).filter_map(|i| i.shot.clone()).collect();
        Self { skipped: items.len() - shots.len(), shots, note: Note { visibility, ..Default::default() }, ..Default::default() }
    }

    fn sending(&self) -> bool {
        self.at.is_some_and(|at| at < self.shots.len())
    }

    /// The upload that is due.
    fn next(&self, steam_root: &Path) -> Option<Request> {
        let shot = self.shots.get(self.at?)?.clone();
        Some(Request::Upload { steam_root: steam_root.to_path_buf(), shot: Box::new(shot), note: self.note.clone() })
    }

    /// One upload has ended. True when it was the last one and all went well.
    fn arrived(&mut self, path: &Path, result: &Result<(), String>) -> bool {
        let Some(at) = self.at.filter(|at| self.shots.get(*at).is_some_and(|s| s.path == path)) else { return false };
        self.failed += usize::from(result.is_err());
        self.error = result.as_ref().err().cloned().or(self.error.take());
        self.at = Some(at + 1);
        // A single one can be tried again at once.
        if self.shots.len() == 1 && result.is_err() {
            self.at = None;
        }
        self.at == Some(self.shots.len()) && self.failed == 0
    }
}

#[derive(Default)]
pub struct Screenshots {
    /// Whose screenshots these are.
    account: model::SteamId,
    /// Those of the account on this computer; `None` until they are read.
    shots: Option<Vec<Shot>>,
    /// Those of the other accounts of this computer. They are only shown.
    others: Vec<Shot>,
    loaded_once: bool,
    /// Those on the profile, of one game or of all.
    profile: HashMap<Option<AppId>, Profile>,
    /// Games with screenshots on the profile.
    profile_games: BTreeMap<AppId, String>,
    /// How much of the cloud for screenshots is used, and its size.
    space: Option<(u64, u64)>,
    filter_app: Option<u64>,
    sort: ShotSort,
    share: Option<Share>,
    /// The visibility that was chosen last. Steam remembers it too.
    visibility: Visibility,
    /// Pictures on their way to files that were chosen.
    saves: Vec<steam::Save>,
    /// What the player is asked to delete.
    delete: Option<Vec<Item>>,
    /// What is being deleted.
    deleting: HashSet<String>,
    viewer: Option<PathBuf>,
    /// How much higher than its picture a card of the page is. The theme says.
    card: f32,
    view: steam::View,
    /// What Steam recorded and the clips; `None` until they are read. Only the
    /// Steam interface asks for them.
    tapes: Option<Vec<Tape>>,
    /// The names of recorded games that aren't from Steam.
    tape_names: HashMap<u64, String>,
    /// The game whose page asked for them last.
    tapes_for: Option<u64>,
    /// Pictures out of recordings.
    stills: Option<video::still::Stills>,
    /// What was chosen last for a video file.
    export: recordings::export::Choice,
    /// Video files that several chosen clips become, one after the other.
    films: std::collections::VecDeque<recordings::export::Queued>,
    /// A picture out of a recording that becomes a screenshot: its game, its size and its points.
    taken: Option<std::sync::mpsc::Receiver<Option<(AppId, (u32, u32), Vec<u8>)>>>,
    /// For the player. The tests that don't play have none.
    rt: Option<tokio::runtime::Handle>,
}

/// What is kept between two starts.
#[derive(Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
struct Saved {
    visibility: Visibility,
    export: recordings::export::Choice,
}

impl Screenshots {
    pub fn new(rt: tokio::runtime::Handle) -> Self {
        Self { rt: Some(rt), ..Default::default() }
    }

    /// Ask for the screenshots of this computer again.
    fn read(&self, ctx: &Ctx) {
        if ui::steam(ctx.theme) {
            self.read_tapes(ctx);
        }
        ctx.send(Command::Screenshots(Request::Local { steam_root: ctx.local.steam_root.clone() }));
    }

    fn reload(&mut self, ctx: &Ctx) {
        self.loaded_once = true;
        self.read(ctx);
        let me = model::account_id(ctx.state.steam_id);
        let others: HashSet<u32> = ctx.local.accounts.iter().map(|a| model::account_id(a.steam_id)).filter(|a| *a != 0 && *a != me).collect();
        self.others = if ctx.local.steam_root.as_os_str().is_empty() { Vec::new() } else { others.into_iter().flat_map(|a| local::screenshots::list(&ctx.local.steam_root, a)).collect() };
    }

    /// The name of a game. `shot` can bring one that Steam wrote down.
    fn game_name(&self, state: &client::State, game: u64, shortcut: Option<&str>) -> String {
        let id = u32::try_from(game).ok();
        let known = id.and_then(|id| state.app_name(id).map(String::from).or_else(|| self.profile_games.get(&id).cloned().filter(|n| !n.is_empty())));
        known.or_else(|| shortcut.map(String::from)).or_else(|| self.tape_names.get(&game).cloned()).unwrap_or_else(|| t!("Unknown App #{n}", n = game))
    }

    /// Deletes what the player was asked about.
    fn delete_now(&mut self, ctx: &Ctx, items: Vec<Item>) {
        for item in items {
            if let Some(tape) = &item.tape {
                self.delete_tape(ctx, tape);
                continue;
            }
            self.deleting.insert(item.key());
            ctx.send(Command::Screenshots(item.delete(&ctx.local.steam_root)));
        }
    }

    /// Sends the upload that is due.
    fn send_next(&self, ctx: &Ctx) {
        if let Some(next) = self.share.as_ref().and_then(|s| s.next(&ctx.local.steam_root)) {
            ctx.send(Command::Screenshots(next));
        }
    }

    /// Everything that belongs to an account.
    fn forget(&mut self) {
        (self.shots, self.loaded_once, self.space) = (None, false, None);
        self.others.clear();
        self.profile.clear();
        self.profile_games.clear();
        self.deleting.clear();
        (self.share, self.delete, self.tapes, self.tapes_for) = (None, None, None, None);
        self.films.clear();
        self.view = steam::View::default();
    }

    fn answer(&mut self, response: &Response, ctx: &mut Ctx) {
        match response {
            Response::Local(shots) => {
                let mut shots = shots.clone();
                // Steam doesn't know the games that were added to Aurora.
                for shot in shots.iter_mut().filter(|s| s.app().is_none() && s.shortcut.is_none()) {
                    let game = shot.game;
                    shot.shortcut = ctx.with_ext("library", |library: &mut super::library::Library, _| library.custom_name(game).map(String::from)).flatten();
                }
                self.shots = Some(shots);
            }
            Response::Space { used, total } => self.space = Some((*used, *total)),
            Response::List { game, page, result } => {
                let list = self.profile.entry(*game).or_default();
                (list.waiting, list.failed) = (false, result.is_err());
                if let Ok(new) = result {
                    list.arrived(*page, new);
                    self.profile_games.extend(new.games.iter().cloned());
                }
            }
            Response::Uploaded { path, result } => {
                ctx.toast(match result {
                    Ok(()) => t!("Uploaded Screenshot"),
                    Err(_) => t!("Failed to upload Screenshot"),
                });
                if self.share.as_mut().is_some_and(|s| s.arrived(path, result)) {
                    self.share = None;
                }
                self.send_next(ctx);
                if !self.share.as_ref().is_some_and(Share::sending) {
                    self.read(ctx);
                    self.profile.values_mut().for_each(|list| list.again = true);
                    self.space = None;
                }
            }
            Response::Deleted { published, path, result } => {
                let key = path.as_ref().map(|p| p.display().to_string()).or_else(|| published.map(|id| format!("online:{id}")));
                key.map(|key| self.deleting.remove(&key));
                match result {
                    Ok(()) => {
                        self.shots.iter_mut().for_each(|list| list.retain(|s| Some(&s.path) != path.as_ref()));
                        for list in self.profile.values_mut() {
                            let before = list.items.len();
                            list.items.retain(|o| Some(o.file.id) != *published);
                            let gone = (before - list.items.len()) as u64;
                            if gone > 0 {
                                list.total = list.total.saturating_sub(gone);
                                list.count();
                            }
                        }
                    }
                    Err(e) => {
                        ctx.toast(t!("Couldn't delete the screenshot: {error}", error = i18n::tr_dyn(e)));
                        self.read(ctx);
                    }
                }
                self.space = None;
            }
        }
        self.view.stale();
    }
}

impl Screenshots {
    /// The questions before a screenshot is deleted or goes to the profile, for
    /// the themes that aren't Steam's.
    fn ask(&mut self, ui: &mut Ui, t: &ui::Theme, ctx: &mut Ctx) {
        if let Some(items) = self.delete.take() {
            let mut answer = None;
            let shown = w::modal(ui.ctx(), egui::Id::unique("delete-screenshot")).show(ui.ctx(), |ui| {
                ui.set_width(380.0);
                ui.label(w::text_bold(t!("Delete Screenshot"), 18.0, t.text));
                ui.label(w::text(t!("This screenshot will be deleted. Continue?"), 13.5, t.text));
                if items.iter().any(Item::uploaded) {
                    ui.label(w::text(t!("What is on your Steam profile is deleted there too. This can't be undone."), 13.5, t.danger));
                }
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if w::button(ui, t, None, t!("Delete"), w::Kind::Danger, w::Size::Md).clicked() {
                        answer = Some(true);
                    }
                    if w::button(ui, t, None, t!("Cancel"), w::Kind::Ghost, w::Size::Md).clicked() {
                        answer = Some(false);
                    }
                });
            });
            match answer.or(shown.should_close().then_some(false)) {
                Some(true) => self.delete_now(ctx, items),
                Some(false) => {}
                None => self.delete = Some(items),
            }
        }
        let Some(mut share) = self.share.take() else { return };
        let sending = share.sending();
        let mut answer = None;
        let shown = w::modal(ui.ctx(), egui::Id::unique("share-screenshots")).show(ui.ctx(), |ui| {
            ui.set_width(420.0);
            ui.label(w::text_bold(t!("Share on Steam"), 18.0, t.text));
            ui.add_enabled_ui(!sending, |ui| {
                ui.add(egui::TextEdit::multiline(&mut share.note.caption).hint_text(t!("Add a caption here")).desired_rows(2).desired_width(f32::INFINITY).char_limit(client::screenshots::CAPTION_MAX));
                ui.horizontal(|ui| {
                    ui.label(w::text(t!("Visibility:"), 13.5, t.text));
                    let now = &mut share.note.visibility;
                    egui::ComboBox::from_id_salt("shot-visibility").selected_text(steam::name_of(*now)).show_ui(ui, |ui| {
                        for v in Visibility::ALL {
                            ui.selectable_value(now, v, steam::name_of(v));
                        }
                    });
                });
                w::check(ui, t, &mut share.note.spoiler, t!("Tag as potential spoiler"));
            });
            // Who will see it stands there before anything is sent.
            ui.label(w::text(steam::meaning(share.note.visibility), 13.0, t.text_dim));
            if let Some(e) = share.error.as_ref().filter(|_| !sending) {
                ui.label(w::text(format!("{}\n{}", t!("This content could not be uploaded"), i18n::tr_dyn(e)), 13.0, t.danger));
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if sending {
                    ui.add(egui::Spinner::new().size(20.0).color(t.accent));
                    return;
                }
                if w::button(ui, t, Some(icons::SEND), t!("Upload"), w::Kind::Primary, w::Size::Md).clicked() {
                    answer = Some(true);
                }
                if w::button(ui, t, None, t!("Cancel"), w::Kind::Ghost, w::Size::Md).clicked() {
                    answer = Some(false);
                }
            });
        });
        match answer.or((shown.should_close() && !sending).then_some(false)) {
            Some(true) => {
                (share.at, share.error) = (Some(0), None);
                self.share = Some(share);
                self.send_next(ctx);
            }
            Some(false) => {}
            None => {
                self.visibility = share.note.visibility;
                self.share = Some(share);
            }
        }
    }
}

/// Why a picture of this game can't be shared: Steam's own words for it.
fn refused(state: &client::State, game: u64) -> Option<&'static str> {
    let app = state.apps.as_ref()?.get(&u32::try_from(game).ok()?)?;
    app.no_media_upload.then(|| t!("Screenshots of this game can't be shared"))
}

impl Extension for Screenshots {
    /// The page of a game shows what was recorded of it.
    fn as_any(&mut self) -> Option<&mut dyn std::any::Any> {
        Some(self)
    }

    fn manifest(&self) -> Manifest {
        Manifest {
            id: "screenshots",
            name: "Screenshots",
            author: "Aurora",
            description: "View, manage, and organize game screenshots",
            core: true,
            ..Manifest::DEFAULT
        }
    }

    fn pages(&self) -> Vec<PageSpec> {
        vec![PageSpec::new("screenshots", "Screenshots", icons::CAMERA).hidden().order(68)]
    }

    /// `arg` is a game, the file name of one of its pictures: "620/20261108142500_1.jpg", or
    /// what was recorded of it: "620/recording".
    fn on_navigate(&mut self, _page: &str, arg: Option<&str>) {
        let (game, picture) = arg.map_or(("", None), |a| a.split_once('/').map_or((a, None), |(game, name)| (game, Some(name))));
        self.filter_app = game.parse().ok();
        self.loaded_once = false;
        self.profile.values_mut().for_each(|list| (list.again, list.failed) = (true, false));
        self.view.show_game(picture);
    }

    fn save(&self) -> Option<String> {
        serde_json::to_string(&Saved { visibility: self.visibility, export: self.export.clone() }).ok()
    }

    fn load(&mut self, data: &str) {
        // At first this was the visibility alone.
        let old = || Saved { visibility: serde_json::from_str(data).unwrap_or_default(), ..Default::default() };
        let saved: Saved = serde_json::from_str(data).unwrap_or_else(|_| old());
        (self.visibility, self.export) = (saved.visibility, saved.export);
    }

    fn tick(&mut self, ctx: &mut Ctx) {
        self.save_some(ctx);
        self.film_some(ctx);
        self.view.rest();
    }

    fn on_event(&mut self, event: &Event, ctx: &mut Ctx) {
        match event {
            Event::Screenshots(response) => self.answer(response, ctx),
            Event::Recordings(response) => self.told(response, ctx),
            // Reading them brings what had to wait into Steam's list.
            Event::LoggedIn { steam_id, .. } => {
                // It comes after a lost connection too: what is open stays, and the profile is asked again.
                if std::mem::replace(&mut self.account, *steam_id) != *steam_id {
                    self.forget();
                }
                self.profile.values_mut().for_each(|list| (list.again, list.waiting, list.failed) = (true, false, false));
                self.read(ctx);
            }
            Event::LoggedOut { .. } => self.forget(),
            Event::GameStopped { .. } => self.read(ctx),
            _ => {}
        }
    }

    fn page(&mut self, _page: &str, ui: &mut Ui, ctx: &mut Ctx) {
        let t = ctx.theme.clone();
        if ui::steam(&t) && ui.ctx().viewport_id() == steam::window_id() {
            return self.steam_page(ui, ctx);
        }
        if !self.loaded_once {
            self.reload(ctx);
        }

        let mut open_shot: Option<PathBuf> = None;
        let mut reload_now = false;
        let mut all: Vec<(Shot, bool)> = self.shots.iter().flatten().map(|s| (s.clone(), true)).chain(self.others.iter().map(|s| (s.clone(), false))).collect();

        egui::Frame::new().inner_margin(Margin::same(22)).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(w::text_bold(format!("{}  {}", icons::CAMERA, t!("Screenshots")), 20.0, t.text));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if w::button(ui, &t, Some(icons::REFRESH), t!("Refresh"), w::Kind::Primary, w::Size::Sm).clicked() {
                        reload_now = true;
                    }
                });
            });
            ui.add_space(10.0);

            let mut app_counts: BTreeMap<u64, (usize, Option<String>)> = BTreeMap::new();
            for (s, _) in &all {
                let entry = app_counts.entry(s.game).or_insert((0, s.shortcut.clone()));
                entry.0 += 1;
            }
            ui.horizontal(|ui| {
                let selected_label = self
                    .filter_app
                    .map(|id| self.game_name(ctx.state, id, app_counts.get(&id).and_then(|c| c.1.as_deref())))
                    .unwrap_or_else(|| t!("All games").to_string());
                egui::ComboBox::from_id_salt("shot-app-filter")
                    .selected_text(w::text(selected_label, 13.0, t.text))
                    .width(240.0)
                    .show_ui(ui, |ui| {
                        if ui.selectable_label(self.filter_app.is_none(), t!("All games")).clicked() {
                            self.filter_app = None;
                        }
                        for (app_id, (count, shortcut)) in app_counts {
                            let name = self.game_name(ctx.state, app_id, shortcut.as_deref());
                            if ui.selectable_label(self.filter_app == Some(app_id), format!("{name} ({count})")).clicked() {
                                self.filter_app = Some(app_id);
                            }
                        }
                    });
                ui.add_space(8.0);
                if w::chip(ui, &t, t!("Newest"), self.sort == ShotSort::Newest).clicked() {
                    self.sort = ShotSort::Newest;
                }
                if w::chip(ui, &t, t!("Oldest"), self.sort == ShotSort::Oldest).clicked() {
                    self.sort = ShotSort::Oldest;
                }
                if w::chip(ui, &t, t!("Name"), self.sort == ShotSort::Name).clicked() {
                    self.sort = ShotSort::Name;
                }
            });
            ui.add_space(12.0);

            let mut visible = std::mem::take(&mut all);
            visible.retain(|(s, _)| self.filter_app.is_none_or(|id| id == s.game));
            match self.sort {
                ShotSort::Newest => visible.sort_by(|(a, _), (b, _)| b.created.cmp(&a.created).then_with(|| b.name.cmp(&a.name))),
                ShotSort::Oldest => visible.sort_by(|(a, _), (b, _)| a.created.cmp(&b.created).then_with(|| a.name.cmp(&b.name))),
                ShotSort::Name => visible.sort_by_key(|(s, _)| s.name.to_lowercase()),
            }

            if visible.is_empty() {
                w::empty(ui, &t, icons::CAMERA, t!("No screenshots yet"), &t!("Take screenshots in-game with {shot} or from the {keys} overlay.", shot = crate::overlay_keys::current().screenshot.label(), keys = crate::overlay_keys::current().overlay.label()));
                return;
            }

            let cols = ((ui.available_width() + 12.0) / 252.0).floor().max(1.0) as usize;
            let card_w = ((ui.available_width() - 12.0 * (cols as f32 - 1.0)) / cols as f32).clamp(180.0, 280.0);
            let img_h = (card_w * 9.0 / 16.0).round();

            let gap = ui.spacing().item_spacing.y;
            ui.spacing_mut().item_spacing.y = gap + 12.0;
            // Only the rows in sight: a picture that is asked for is decoded and kept.
            egui::ScrollArea::vertical().id_salt("shots-grid").auto_shrink([false, false]).show_rows(ui, img_h + self.card, visible.len().div_ceil(cols), |ui, rows| {
                for row in visible.chunks(cols).skip(rows.start).take(rows.len()) {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing = vec2(12.0, gap);
                        for (shot, mine) in row {
                            let game_name = self.game_name(ctx.state, shot.game, shot.shortcut.as_deref());
                            let item = Item { shot: Some(shot.clone()), ..Default::default() };
                            let frame_resp = egui::Frame::new()
                                .fill(t.surface)
                                .stroke(Stroke::new(1.0, t.border))
                                .corner_radius(t.corner_small())
                                .inner_margin(Margin::same(8))
                                .show(ui, |ui| ui.vertical(|ui| {
                                    ui.set_width(card_w - 16.0);
                                    let (img_rect, img_resp) = ui.allocate_exact_size(vec2(card_w - 16.0, img_h), Sense::click());
                                    picture(ui, &t, img_rect, &item.drawn(img_rect.width() * ui.ctx().pixels_per_point()));
                                    if img_resp.on_hover_cursor(egui::CursorIcon::ZoomIn).clicked() {
                                        open_shot = Some(shot.path.clone());
                                    }
                                    ui.add_space(6.0);
                                    ui.add(egui::Label::new(w::text_semibold(&game_name, 13.0, t.text)).truncate());
                                    ui.horizontal(|ui| {
                                        let when = if shot.created > 0 { ui::date(shot.created) } else { shot.name.clone() };
                                        ui.add(egui::Label::new(w::text(when, 11.5, t.text_dim)).truncate());
                                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                            let busy = self.deleting.contains(&item.key());
                                            if *mine && !busy && w::icon_button(ui, &t, icons::TRASH, t!("Delete"), false, 0).clicked() {
                                                self.delete = Some(vec![item.clone()]);
                                            }
                                            if *mine && item.can_share() && refused(ctx.state, shot.game).is_none() && w::icon_button(ui, &t, icons::SEND, t!("Share on Steam"), false, 0).clicked() {
                                                self.share = Some(Share::new(std::slice::from_ref(&item), self.visibility));
                                            }
                                            if w::icon_button(ui, &t, icons::FOLDER, t!("Open folder"), false, 0).clicked() {
                                                if let Some(dir) = shot.path.parent() {
                                                    let _ = open::that_detached(dir);
                                                }
                                            }
                                        });
                                    });
                                }))
                                .response;
                            let card = frame_resp.rect.height() - img_h;
                            if (std::mem::replace(&mut self.card, card) - card).abs() > 0.1 {
                                ui.ctx().request_repaint();
                            }
                            if frame_resp.hovered() {
                                ui.painter().rect_stroke(frame_resp.rect, t.corner_small(), Stroke::new(1.5, t.accent), egui::StrokeKind::Inside);
                            }
                        }
                    });
                }
            });
        });

        if reload_now {
            self.reload(ctx);
        }
        if open_shot.is_some() {
            self.viewer = open_shot;
        }
        self.ask(ui, &t, ctx);

        // Lightbox preview modal
        if let Some(view_path) = self.viewer.clone() {
            let mut close = ui.input(|i| i.key_pressed(egui::Key::Escape));
            ui::widgets::modal(ui.ctx(), egui::Id::unique("screenshot-viewer-modal")).show(ui.ctx(), |ui| {
                ui.set_width(820.0);
                ui.horizontal(|ui| {
                    let name = view_path.file_name().unwrap_or_default().to_string_lossy().into_owned();
                    ui.label(w::text_semibold(name, 14.5, t.text));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if w::button(ui, &t, Some(icons::X), t!("Close"), w::Kind::Secondary, w::Size::Sm).clicked() {
                            close = true;
                        }
                        if w::button(ui, &t, Some(icons::COPY), t!("Copy path"), w::Kind::Secondary, w::Size::Sm).clicked() {
                            ui.ctx().copy_text(view_path.display().to_string());
                        }
                        if w::button(ui, &t, Some(icons::FOLDER), t!("Open folder"), w::Kind::Primary, w::Size::Sm).clicked() {
                            if let Some(dir) = view_path.parent() {
                                let _ = open::that_detached(dir);
                            }
                        }
                    });
                });
                ui.add_space(8.0);
                let (rect, _) = ui.allocate_exact_size(vec2(820.0, 480.0), Sense::hover());
                picture(ui, &t, rect, &crate::local_art::picture(&view_path));
            });
            if close {
                self.viewer = None;
            }
        }
    }
}

/// A picture of this computer inside `rect`, as large as fits.
fn picture(ui: &Ui, t: &ui::Theme, rect: Rect, uri: &str) {
    if !w::paint_contain(ui, rect, uri, egui::Align2::CENTER_CENTER) {
        match w::image_state(ui, uri) {
            w::ImageState::Missing => w::placeholder(ui, t, rect, t!("This screenshot can't be shown"), t.corner_small()),
            _ => w::skeleton(ui, t, rect, t.corner_small()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(super) fn shot(game: u64, name: &str, created: u64) -> Shot {
        Shot { game, name: name.into(), path: PathBuf::from(format!("/shots/{game}/{name}")), created, bytes: 1000, ..Default::default() }
    }

    fn online(id: u64, app_id: AppId, created: u64) -> Online {
        Online { file: client::hub::FileEntry { id, app_id, created, ..Default::default() }, handle: id + 1000, ..Default::default() }
    }

    #[test]
    fn a_picture_that_is_here_and_on_the_profile_is_one() {
        let (mut by_page, mut by_handle) = (shot(620, "a.jpg", 50), shot(620, "b.jpg", 40));
        by_page.note.published = Some(1);
        by_handle.note.handle = Some(1002);
        let shots = [by_page, by_handle, shot(440, "c.jpg", 60)];
        let profile = [online(1, 620, 55), online(2, 620, 41), online(3, 620, 45)];
        let all = merge(&shots, &profile, None);
        let ids: Vec<_> = all.iter().map(|i| (i.created(), i.shot.is_some(), i.page())).collect();
        assert_eq!(ids, [(60, true, None), (50, true, Some(1)), (45, false, Some(3)), (40, true, Some(2))], "at the time when they were taken");
        assert_eq!(all.iter().map(Item::can_share).collect::<Vec<_>>(), [true, false, false, false]);
        assert_eq!(merge(&shots, &[], Some(440)).len(), 1);
        // What is deleted: everywhere it is.
        let Request::Delete { published, handle, shot, .. } = all[3].delete(Path::new("/steam")) else { panic!() };
        assert_eq!((published, handle, shot.unwrap().name.as_str()), (Some(2), Some(1002), "b.jpg"));
        let Request::Delete { published: None, handle: None, shot: Some(_), .. } = all[0].delete(Path::new("/steam")) else { panic!("nothing on the profile") };
        // A game that isn't from Steam can't be named there.
        assert!(!Item { shot: Some(super::tests::shot(0x8000_0007, "d.jpg", 1)), ..Default::default() }.can_share());
    }

    #[test]
    fn an_upload_is_for_oneself_until_somebody_chooses() {
        let mut there = shot(620, "there.jpg", 1);
        there.note.published = Some(1);
        let items: Vec<Item> = [shot(620, "a.jpg", 3), there, shot(620, "b.jpg", 2)].map(|s| Item { shot: Some(s), ..Default::default() }).into();
        let mut share = Share::new(&items, Visibility::default());
        assert_eq!((share.shots.len(), share.skipped, share.note.visibility), (2, 1, Visibility::Private), "the first time");
        assert!(share.next(Path::new("")).is_none(), "nothing before the click");
        share.at = Some(0);
        let sent = |share: &Share| if let Some(Request::Upload { shot, note, .. }) = share.next(Path::new("")) { (shot.name, note.visibility) } else { panic!("nothing is sent") };
        assert_eq!(sent(&share), ("a.jpg".into(), Visibility::Private));
        assert!(!share.arrived(Path::new("/shots/620/other.jpg"), &Ok(())) && share.at == Some(0), "not the one that is on its way");
        assert!(!share.arrived(Path::new("/shots/620/a.jpg"), &Err("busy".into())));
        assert_eq!(sent(&share).0, "b.jpg");
        assert!(!share.arrived(Path::new("/shots/620/b.jpg"), &Ok(())), "it stays open to say what failed");
        assert_eq!((share.failed, share.sending(), share.error.as_deref()), (1, false, Some("busy")));
        // A single one can be tried again, and closes the question when it is there.
        let mut one = Share { at: Some(0), ..Share::new(&items[..1], Visibility::Friends) };
        assert!(!one.arrived(Path::new("/shots/620/a.jpg"), &Err("busy".into())) && one.at.is_none());
        (one.at, one.failed) = (Some(0), 0);
        assert!(one.arrived(Path::new("/shots/620/a.jpg"), &Ok(())));
    }
}
