//! The library in the Steam interface: a child module of `builtin::library`,
//! so that its views reach the private state and the helpers of the library.
//! Each view is a file of its own with its own [`State`].

use super::*;

#[path = "library_album.rs"]
mod album;
#[path = "library_cd_keys.rs"]
mod cd_keys;
#[path = "library_collections.rs"]
mod collections;
#[path = "controller_layout.rs"]
mod controller_layout;
#[path = "library_dialogs.rs"]
mod dialogs;
#[path = "library_downloads.rs"]
mod downloads;
#[path = "library_filter.rs"]
mod filter;
#[path = "library_game.rs"]
mod game;
#[path = "library_game_menu.rs"]
mod game_menu;
#[path = "library_give_up.rs"]
mod give_up;
#[path = "library_home.rs"]
mod home;
#[path = "library_recent.rs"]
mod recent;
#[path = "library_side.rs"]
mod side;
#[path = "settings_library.rs"]
mod settings;
#[path = "library_small_mode.rs"]
mod small_mode;

pub(crate) use downloads::WaitingUpdate;
pub(crate) use filter::languages;
pub(super) use game_menu::custom_menu;
pub(crate) use give_up::offered as removal_offered;
pub(super) use home::Saved as Home;
pub(super) use side::Kept;

/// What the views remember between frames, one structure per file.
/// It is the field `steam` of [`Library`].
#[derive(Default)]
#[allow(dead_code)] // each view reads its own part once it is written
pub(super) struct State {
    /// What the column keeps across restarts, see `Saved::steam`.
    pub(super) kept: Kept,
    side: side::State,
    filter: filter::State,
    pub(super) home: home::State,
    collections: collections::State,
    game: game::State,
    game_menu: game_menu::State,
    give_up: give_up::State,
    dialogs: dialogs::State,
    small_mode: small_mode::State,
    recent: recent::State,
    cd_keys: Option<cd_keys::Keys>,
    album: album::State,
    /// The window for the controller layout of a game.
    layout: controller_layout::State,
    /// The game whose properties are on screen.
    pub(super) properties: Option<AppId>,
    /// A window of its own opened something in the main window, which has to come to the front.
    pub(super) to_main: bool,
}

impl State {
    /// The dynamic collections are to be filled again.
    pub(super) fn refill(&mut self) {
        self.filter.filled = None;
    }

    /// Whether a game waits for the player to have read its product key.
    pub(super) fn key_before_start(&self) -> bool {
        self.cd_keys.as_ref().is_some_and(|k| k.start.is_some())
    }

    pub(super) fn on_event(&mut self, event: &client::Event) {
        use client::Event::{Apps, Family, FriendApps, LoggedIn, PlayNext, PlayerGames, PreferredCopyChanged, PrivateApps, PrivateAppsChanging};
        self.recent.on_event(event);
        if let client::Event::DownloadFinished { app_id, .. } | client::Event::MoveFinished { app_id, .. } | client::Event::VerifyFinished { app_id, .. } = event {
            crate::music::player().forget(*app_id);
        }
        self.layout.on_event(event);
        match event {
            client::Event::CdKey { app_id, result } => {
                if let Some(open) = &mut self.cd_keys {
                    open.answered(*app_id, result);
                }
            }
            client::Event::LoggedOut { .. } => self.cd_keys = None,
            LoggedIn { steam_id, .. } => {
                self.cd_keys = self.cd_keys.take().filter(|k| k.account == *steam_id);
                self.filter.signed_in(*steam_id);
            }
            Apps(_) | PlayerGames { .. } | FriendApps { .. } | Family { .. } | PreferredCopyChanged { .. } | PrivateApps(_) | PrivateAppsChanging { .. } => self.refill(),
            PlayNext(answer) => self.home.suggest(answer),
            _ => {}
        }
    }
}

/// What the views keep across restarts, as another version of Aurora may have
/// written it. A field that this one cannot read gets its default, and the
/// others are kept, like the rest of the library's file.
pub(super) fn lenient<'de, D: serde::Deserializer<'de>, T: serde::de::DeserializeOwned + Serialize + Default>(from: D) -> Result<T, D::Error> {
    use serde_json::{Value, from_value, to_value};
    let saved = Value::deserialize(from)?;
    if let Ok(all) = from_value(saved.clone()) {
        return Ok(all);
    }
    let (Value::Object(saved), Ok(Value::Object(mut known))) = (saved, to_value(T::default())) else { return Ok(T::default()) };
    for (key, value) in saved {
        let mut with = known.clone();
        with.insert(key, value);
        if from_value::<T>(Value::Object(with.clone())).is_ok() {
            known = with;
        }
    }
    Ok(from_value(Value::Object(known)).unwrap_or_default())
}

/// A library without a window, for the tests of the views.
#[cfg(test)]
mod bench {
    use super::*;
    use egui::{Event, PointerButton, Pos2, Shape};

    pub(super) struct Bench {
        pub egui: egui::Context,
        pub theme: Theme,
        pub state: client::State,
        pub local: local::LocalState,
        pub library: Library,
        pub size: egui::Vec2,
        /// With the column beside the page.
        pub column: bool,
        /// What the client was asked for.
        pub sent: Vec<Command>,
        /// What the views asked the app for.
        pub actions: Vec<extensions::Action>,
        time: f64,
    }

    /// What a frame has painted: rectangles, and texts with where they are.
    #[derive(Default)]
    pub(super) struct Painted {
        pub rects: Vec<(Rect, Color32)>,
        pub texts: Vec<(Rect, String)>,
    }

    impl Painted {
        pub fn walk(&mut self, shape: &Shape) {
            match shape {
                Shape::Rect(r) => self.rects.push((r.rect, r.fill)),
                Shape::Text(t) => self.texts.push((t.visual_bounding_rect(), t.galley.job.text.clone())),
                Shape::Vec(parts) => parts.iter().for_each(|s| self.walk(s)),
                _ => {}
            }
        }

        /// Where `text` stands.
        pub fn text(&self, text: &str) -> Rect {
            self.texts.iter().find(|t| t.1 == text).unwrap_or_else(|| panic!("no {text:?} in {:?}", self.texts.iter().map(|t| &t.1).collect::<Vec<_>>())).0
        }

        pub fn has(&self, text: &str) -> bool {
            self.texts.iter().any(|t| t.1 == text)
        }
    }

    pub(super) fn press(button: PointerButton, pos: Pos2, pressed: bool) -> Event {
        Event::PointerButton { pos, button, pressed, modifiers: Default::default() }
    }

    impl Bench {
        /// Games are (id, minutes played, last played); the first ones are installed.
        pub fn new(games: &[(AppId, u64, u64)], installed: usize) -> Self {
            let egui = egui::Context::default();
            ui::install_fonts(&egui);
            let theme = Theme { widget_style: ui::WidgetStyle::Steam, ..Theme::nevko() };
            theme.apply(&egui);
            let mut state = client::State {
                apps: Some(games.iter().map(|g| (g.0, model::OwnedApp { app_id: g.0, name: format!("Game {}", g.0), kind: "game".into(), ..Default::default() })).collect()),
                ..Default::default()
            };
            let owned = |g: &(AppId, u64, u64)| model::PlayerGame {
                app_id: g.0,
                name: format!("Game {}", g.0),
                playtime_minutes: g.1,
                playtime_2weeks: 0,
                last_played: Some(g.2).filter(|t| *t > 0),
                icon: None,
            };
            state.player_games.insert(state.steam_id, Ok(games.iter().map(owned).collect()));
            let here = |g: &(AppId, u64, u64)| InstalledGame {
                app_id: g.0,
                name: format!("Game {}", g.0),
                install_dir: PathBuf::new(),
                library: PathBuf::new(),
                size_on_disk: u64::from(g.0) << 30,
                last_updated: None,
                last_update_bytes: None,
                last_played: Some(g.2).filter(|t| *t > 0),
                playtime_minutes: Some(g.1),
                state: model::InstallState::Installed,
            };
            let local = local::LocalState { games: games[..installed].iter().map(here).collect(), ..Default::default() };
            Self { egui, theme, state, local, library: Library::default(), size: egui::vec2(1008.0, 1254.0), column: false, sent: Vec::new(), actions: Vec::new(), time: 0.0 }
        }

        pub fn with<R>(&mut self, f: impl FnOnce(&mut Library, &mut Ctx) -> R) -> R {
            let (sender, mut sent) = tokio::sync::mpsc::unbounded_channel();
            let client = client::Client::from_sender(sender);
            let (mut registry, mut actions) = (extensions::Registry::default(), Vec::new());
            let done = f(&mut self.library, &mut Ctx::new(&self.state, &self.local, &self.theme, 1.0, &client, &mut registry, &mut actions));
            self.sent.extend(std::iter::from_fn(|| sent.try_recv().ok()));
            self.actions.extend(actions);
            done
        }

        /// One frame of the page that is open, a tenth of a second after the last one.
        pub fn frame(&mut self, events: Vec<Event>) -> Painted {
            self.time += 0.1;
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, self.size)), time: Some(self.time), events, ..Default::default() };
            let (egui, theme, with_column) = (self.egui.clone(), self.theme.clone(), self.column);
            let mut out = self.with(|library, ctx| {
                egui.run_ui(input, |ui| {
                    match (library.collections_view, library.hidden_only) {
                        _ if with_column => assert!(library.steam_page(ui, &theme, ctx)),
                        (Some(CollectionsView::Overview), _) => library.collections_overview(ui, &theme, ctx),
                        (Some(CollectionsView::Detail(i)), _) => library.collection_detail(i, ui, &theme, ctx),
                        (None, true) => library.hidden_games_page(ui, &theme, ctx),
                        (None, false) => library.home(ui, &theme, ctx),
                    }
                    library.steam_end_renaming(ui);
                })
            });
            out.textures_delta.clear();
            let mut painted = Painted::default();
            out.shapes.iter().for_each(|s| painted.walk(&s.shape));
            painted
        }

        /// One frame of what stands over the page, with the texts that it copied.
        pub fn over(&mut self, events: Vec<Event>, mut add: impl FnMut(&mut Library, &mut Ui, &mut Ctx)) -> (Painted, Vec<String>) {
            self.time += 0.1;
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, self.size)), time: Some(self.time), events, ..Default::default() };
            let egui = self.egui.clone();
            let mut out = self.with(|library, ctx| egui.run_ui(input, |ui| add(library, ui, ctx)));
            out.textures_delta.clear();
            let mut painted = Painted::default();
            out.shapes.iter().for_each(|s| painted.walk(&s.shape));
            let copied = out.platform_output.commands.into_iter().filter_map(|c| if let egui::OutputCommand::CopyText(text) = c { Some(text) } else { None }).collect();
            (painted, copied)
        }

        /// The frames of a click, and the first one after it.
        pub fn click(&mut self, pos: Pos2) -> Painted {
            self.click_with(PointerButton::Primary, pos)
        }

        pub fn click_with(&mut self, button: PointerButton, pos: Pos2) -> Painted {
            for events in [vec![Event::PointerMoved(pos)], vec![press(button, pos, true)], vec![press(button, pos, false)]] {
                self.frame(events);
            }
            self.frame(vec![])
        }

        /// The button goes down on `from` and up on `to`.
        pub fn drag(&mut self, from: Pos2, to: Pos2) -> Painted {
            let button = PointerButton::Primary;
            for events in [vec![Event::PointerMoved(from)], vec![press(button, from, true)], vec![Event::PointerMoved(from.lerp(to, 0.5))], vec![Event::PointerMoved(to)]] {
                self.frame(events);
            }
            self.frame(vec![press(button, to, false)]);
            self.frame(vec![])
        }
    }
}
