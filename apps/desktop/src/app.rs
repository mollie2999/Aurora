//! App root: owns the engine, the state snapshot, extensions, prefs and the overlay.

use crate::builtin::group_chat::ChatTarget;
use crate::links::{Web, WebPages};
use crate::power::Power;
use crate::tray::TrayCmd;
use client::{Client, Command, Event, SavedAccount, State, state::Phase};
use extensions::{Action, Env, Registry};
use local::LocalState;
use model::voice::{CallEnd, CallLine, VoiceEvent};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, mpsc};
use ui::Theme;

/// Shared theme manager state between `SteamApp` and `Settings → Appearance`.
pub struct ThemeState {
    pub manager: themes::ThemeManager,
    pub hot_reload: bool,
    pub last_error: Option<String>,
    pub dirty: bool,
    pub revision: u64,
}

pub type SharedThemeManager = Arc<Mutex<ThemeState>>;
pub type SharedLibraryLayout = Arc<Mutex<Vec<themes::Node>>>;

pub(crate) fn lcd_subpixel_enabled(theme: &Theme) -> bool {
    // The text of the Steam client is plain grey, also on Linux.
    cfg!(target_os = "linux") && !ui::steam(theme) && std::env::var("STEAMRS_LCD").as_deref() != Ok("0")
}

/// Speak the language of the player. Returns false when none was chosen
/// anywhere yet: then it is the one of the system.
pub(crate) fn use_language(prefs: &Prefs) -> bool {
    // `--lang=en` / `--lang=ru` overrides the saved choice (screenshots, testing).
    let flag = std::env::args().find_map(|a| a.strip_prefix("--lang=").map(String::from));
    // The language picked in setup counts until one is chosen in the app.
    let from_setup = || std::fs::read_to_string(client::store::config_dir().join("language")).ok().map(|s| s.trim().to_string());
    let chosen = flag.or_else(|| prefs.language.clone()).or_else(from_setup);
    i18n::set_language(chosen.as_deref().and_then(i18n::Lang::from_code).unwrap_or_else(i18n::Lang::detect));
    chosen.is_some()
}

#[derive(Serialize, Deserialize)]
#[serde(default)]
pub struct Prefs {
    pub theme: Theme,
    pub zoom: f32,
    pub disabled: Vec<String>,
    pub ext_data: HashMap<String, String>,
    pub page: String,
    pub friends_open: bool,
    pub overlay_enabled: bool,
    /// What opens the overlay in a game and what takes a screenshot there.
    #[serde(default)]
    pub overlay_keys: crate::overlay_keys::OverlayKeys,
    #[serde(default)]
    pub fps_counter: crate::builtin::settings::FpsCorner,
    #[serde(default)]
    pub fps_high_contrast: bool,
    /// Show the "What's new" news shelf on the library home.
    #[serde(default = "yes")]
    pub show_whats_new: bool,
    #[serde(default)]
    pub steam_profile_ui: bool,
    /// Account to sign in automatically at startup (cleared on log out).
    pub auto_login: Option<String>,
    /// Interface language code; `None` follows the system.
    pub language: Option<String>,
    /// The first-launch language question was answered.
    pub language_asked: bool,
    pub close_to_tray: bool,
    /// The system's title bar and borders instead of our own (chrome.rs).
    #[serde(default)]
    pub system_title_bar: bool,
    /// Where the pages of Steam's website open (Linux). People from before this
    /// setting keep the browser.
    #[serde(default = "in_the_browser")]
    pub web_pages: WebPages,
    /// Show the account picker at startup instead of signing in automatically.
    pub ask_account: bool,
    #[serde(default = "yes")]
    pub auto_updates: bool,
    #[serde(default = "yes")]
    pub cloud: bool,
    #[serde(default = "yes")]
    pub toast_messages: bool,
    #[serde(default = "yes")]
    pub toast_notifications: bool,
    /// Desktop notifications while the window is hidden. The friend kinds start
    /// as in Steam.
    #[serde(default = "yes")]
    pub notify_friend_game: bool,
    #[serde(default)]
    pub notify_friend_online: bool,
    #[serde(default = "yes")]
    pub notify_download: bool,
    /// Offline mode was on at exit: start offline again, like Steam.
    pub wants_offline: bool,
    /// Start in offline mode by itself when Steam can't be reached.
    pub auto_offline: bool,
    /// The status to sign in with (`None`: the one used last).
    #[serde(default)]
    pub startup_status: Option<model::PersonaState>,
    /// Friends pinned to the top of the list ("Favorites"), like Steam.
    #[serde(default)]
    pub favorite_friends: Vec<u64>,
    /// The friends list and the chats of the Steam interface.
    #[serde(default)]
    pub steam_friends: crate::steam::friends::Saved,
    /// Mouse wheel and touchpad scroll distance, as a multiple of egui's.
    pub scroll_speed: f32,
    /// Glide mouse-wheel steps over a few frames (egui's smoothing).
    pub smooth_scroll: bool,
    /// Draw the main window at most 60 times a second, even on faster
    /// monitors (Settings > Accessibility).
    #[serde(default)]
    pub cap_fps: bool,
    /// Room effects of the chats are told, but do not fly.
    #[serde(default)]
    pub still_room_effects: bool,
    /// The player has seen the one-time notice for Steam-DRM games (how they
    /// start through a background Steam instance).
    #[serde(default)]
    pub drm_host_ack: bool,
    /// Linux: a Proton/compat tool (internal name) chosen to run Windows games
    /// with, instead of Steam's pick. `None` follows Steam's choice.
    #[serde(default)]
    pub proton_override: Option<String>,
    /// Linux: a Proton forced for single games (their Manage menu).
    #[serde(default)]
    pub proton_per_app: std::collections::BTreeMap<model::AppId, String>,
    /// Games whose first-launch anti-cheat warning was accepted.
    pub anti_cheat_acknowledged: BTreeSet<model::AppId>,
    /// Linux: compile a game's shaders before it starts (Settings > Downloads).
    #[serde(default = "yes")]
    pub precompile_shaders: bool,
    /// Steam's "Allow downloads during gameplay", set before every game.
    #[serde(default)]
    pub gameplay_downloads: bool,
    /// Global controller & Steam Input settings (Settings → Controller).
    #[serde(default)]
    pub controller: client::ControllerSettings,
    /// Per-game selected Steam Input configuration (Auto, LocalFile, Workshop).
    #[serde(default)]
    pub controller_bindings: std::collections::BTreeMap<model::AppId, client::BindingChoice>,
    /// The main window's last size, position and maximized state, restored on
    /// the next run (the sign-in and splash windows always center small).
    #[serde(default)]
    pub win_size: Option<[f32; 2]>,
    #[serde(default)]
    pub win_pos: Option<[f32; 2]>,
    #[serde(default)]
    pub win_maximized: bool,
    /// Active installed theme id (`None` = Default Aurora UI).
    #[serde(default)]
    pub active_theme_id: Option<String>,
    /// Watch active theme files on disk and hot-reload on change.
    #[serde(default)]
    pub hot_reload_themes: bool,
    /// Compact single-column library Small Mode (`View -> Small Mode`).
    #[serde(default)]
    pub small_mode: bool,
    /// Start in Big Picture after signing in (or from login on Steam Deck).
    pub bigpicture_start: bool,
    /// True once the user explicitly toggled `bigpicture_start` in Settings.
    /// Until then, Steam Deck hardware auto-starts in Big Picture even if an
    /// older release saved `bigpicture_start: false`.
    #[serde(default)]
    pub bigpicture_start_explicit: bool,
    /// Big Picture interface scale relative to its screen size.
    pub bigpicture_scale: f32,
    pub bigpicture_library: u8,
    pub bigpicture_swap_ab: bool,
    pub bigpicture_repeat: u8,
    pub bigpicture_stick: u8,
    /// Which button glyphs Big Picture shows in its hint bar (Auto / Controller / Keyboard).
    #[serde(default)]
    pub bigpicture_hints: crate::bigpicture::ButtonHintMode,
    /// Subtle haptic ticks on Steam Deck touchpads when crossing OSK keys (click feedback is always on).
    #[serde(default = "yes")]
    pub osk_touchpad_haptics: bool,
}

fn yes() -> bool {
    true
}

fn in_the_browser() -> WebPages {
    WebPages::Browser
}

impl Default for Prefs {
    fn default() -> Self {
        Self {
            theme: Theme::default(),
            zoom: 1.0,
            disabled: Vec::new(),
            ext_data: HashMap::new(),
            page: "library".into(),
            friends_open: true,
            overlay_enabled: true,
            overlay_keys: Default::default(),
            fps_counter: crate::builtin::settings::FpsCorner::Off,
            fps_high_contrast: false,
            show_whats_new: true,
            steam_profile_ui: false,
            auto_login: None,
            language: None,
            language_asked: false,
            close_to_tray: true,
            system_title_bar: false,
            web_pages: Default::default(),
            ask_account: false,
            auto_updates: true,
            cloud: true,
            toast_messages: true,
            toast_notifications: true,
            notify_friend_game: true,
            notify_friend_online: false,
            notify_download: true,
            wants_offline: false,
            auto_offline: false,
            startup_status: None,
            favorite_friends: Vec::new(),
            steam_friends: Default::default(),
            scroll_speed: SCROLL_SPEED,
            smooth_scroll: true,
            cap_fps: false,
            still_room_effects: false,
            drm_host_ack: false,
            proton_override: None,
            proton_per_app: Default::default(),
            anti_cheat_acknowledged: BTreeSet::new(),
            precompile_shaders: true,
            gameplay_downloads: false,
            controller: client::ControllerSettings::default(),
            controller_bindings: Default::default(),
            win_size: None,
            win_pos: None,
            win_maximized: false,
            active_theme_id: None,
            hot_reload_themes: false,
            small_mode: false,
            bigpicture_start: false,
            bigpicture_start_explicit: false,
            bigpicture_scale: 1.0,
            bigpicture_library: 0,
            bigpicture_swap_ab: false,
            bigpicture_repeat: 1,
            bigpicture_stick: 1,
            bigpicture_hints: crate::bigpicture::ButtonHintMode::Auto,
            osk_touchpad_haptics: true,
        }
    }
}

/// How long friends' states keep coming in after a sign-in or a reconnection.
const FRIENDS_SETTLE: std::time::Duration = std::time::Duration::from_secs(30);

/// How long a start in the tray waits for the desktop to bring up its tray.
const TRAY_HOST_WAIT: std::time::Duration = std::time::Duration::from_secs(20);

#[derive(Default)]
pub struct Activate {
    pub key: String,
    pub busy: bool,
    pub result: Option<Result<Vec<String>, String>>,
}

pub struct Toast {
    pub title: String,
    pub body: String,
    /// When it came up, and when it goes.
    pub since: f64,
    pub until: f64,
    pub news: News,
    /// Tells it from the others on screen, which can say the same.
    pub serial: u64,
}

impl Toast {
    /// Seconds that one stays.
    pub const TIME: f64 = 5.0;
    /// How many the window shows at most.
    pub const SHOWN: usize = 4;

    /// Adds it to `toasts`. With `join`, a message takes the place of the one
    /// before it in the same chat while that is in sight, as in the
    /// notifications of the desktop.
    fn add(self, toasts: &mut Vec<Toast>, join: bool) {
        let first = toasts.len().saturating_sub(Self::SHOWN);
        let chat = |news: &News| if let News::Message { to, .. } = news { Some(*to) } else { None };
        let same = toasts[first..].iter_mut().find(|t| join && t.until > self.since && chat(&t.news).is_some() && chat(&t.news) == chat(&self.news));
        match same {
            Some(old) => *old = Toast { since: old.since, serial: old.serial, ..self },
            None => toasts.push(self),
        }
    }
}

/// What to do about a download or a running game when the app is to exit.
pub(crate) enum ExitAnswer {
    Exit,
    /// Go on without the window.
    Tray,
    Stay,
}

/// An exit that waits for saves on their way to Steam Cloud, or the computer
/// that waits for them before it is suspended, turned off or restarted.
#[derive(Debug, Clone)]
pub(crate) struct ExitWait {
    since: std::time::Instant,
    /// What the computer is to do then. `None`: Aurora exits.
    power: Option<Power>,
    /// Aurora exits to install an update of itself.
    update: bool,
    /// The games that have closed or are told to, and whose saves the session
    /// hasn't sent yet. It takes up to 3 s to see that a game has closed. `None`
    /// until it is known which ones run.
    closed: Option<Vec<model::AppId>>,
}

impl ExitWait {
    /// What isn't sent by then goes up after the next sign-in.
    const LIMIT: std::time::Duration = std::time::Duration::from_secs(60);

    /// How often to look which games run, before the exit and during it.
    const LOOK: std::time::Duration = std::time::Duration::from_secs(3);

    /// The games whose saves Aurora sends once they have closed are known, each with
    /// whether it runs. Returns the one to close: Aurora can exit without a game
    /// that runs. The computer ends it, too late for its saves to be sent.
    /// shortcut: only the one that was started last (`playing`) is closed for that.
    fn know(&mut self, games: &[(model::AppId, bool)], playing: Option<model::AppId>) -> Option<model::AppId> {
        let ends = matches!(self.power, Some(Power::TurnOff | Power::Restart));
        if let Some(closed) = &mut self.closed {
            // One had only begun to start. One that was told to close takes a moment.
            closed.retain(|id| ends || !games.contains(&(*id, true)));
            return None;
        }
        let stop = games.iter().find(|(id, runs)| *runs && ends && Some(*id) == playing).map(|g| g.0);
        self.closed = Some(games.iter().filter(|(id, runs)| !runs || Some(*id) == stop).map(|g| g.0).collect());
        stop
    }

    /// `open`: the games whose saves the session hasn't sent yet, see
    /// [`client::offline::cloud_open`].
    fn over(&self, state: &client::State, open: &[model::AppId], now: std::time::Instant) -> bool {
        let to_come = self.closed.as_ref().is_none_or(|closed| closed.iter().any(|id| open.contains(id)));
        (state.cloud_sending.is_empty() && !to_come) || now.saturating_duration_since(self.since) >= Self::LIMIT
    }

    pub(crate) fn title(&self) -> &'static str {
        self.power.map_or(i18n::t!("Shutdown"), Power::label)
    }

    /// The button that ends the wait.
    pub(crate) fn skip(&self) -> &'static str {
        self.power.map_or(i18n::t!("Exit Now"), Power::label)
    }
}

/// Those of `games` that still run. The saves of one that has closed are sent.
fn still_run<'a>(games: &'a [model::AppId], state: &'a client::State) -> impl Iterator<Item = model::AppId> + 'a {
    games.iter().copied().filter(|id| !state.cloud_sending.contains(id))
}

/// Takes the texts out of `actions` from the place `from` on. Those that `tell`
/// can't tell now are returned: a pop-up is gone after [`Toast::TIME`], and nobody
/// sees it beside the sign-in or in a window that is hidden.
fn put_by(actions: &mut Vec<Action>, from: usize, mut tell: impl FnMut(&str) -> bool) -> Vec<String> {
    let mut late = Vec::new();
    for action in actions.split_off(from) {
        match action {
            Action::Toast(text) if tell(&text) => {}
            Action::Toast(text) => late.push(text),
            other => actions.push(other),
        }
    }
    late
}

/// Whether a later start of Aurora brings up the window. An exit that waits is
/// called off then.
fn wants_window(request: &crate::links::LinkRequest, exit: &mut Option<ExitWait>) -> bool {
    let wants = request.arg != crate::links::STAY_HIDDEN;
    if wants {
        *exit = None;
    }
    wants
}

/// What a pop-up is about. The Steam interface has a picture for it, and a
/// click opens it.
#[derive(Debug, Clone)]
pub enum News {
    /// Only what its text says.
    Text,
    Message { from: model::SteamId, to: ChatTarget, text: String },
    Friend(model::SteamId, crate::notify::FriendNews),
    /// A friend calls.
    Call(model::SteamId),
    Steam(Box<model::Notification>),
    Download(model::AppId),
}

/// Where a piece of news goes.
#[derive(Debug, PartialEq)]
enum Way {
    Desktop,
    /// The pop-ups of the window, which the overlay of a game shows too.
    Window,
}

/// The way of what [`SteamApp::notify`] found. The overlay has pop-ups of its
/// own for friends. In a game the library tells of a finished download, but not
/// in the Steam interface.
fn way(news: &News, ingame: bool, hidden: bool, steam: bool) -> Option<Way> {
    match (ingame, hidden) {
        (true, _) => (steam && matches!(news, News::Download(_))).then_some(Way::Window),
        (false, true) => Some(Way::Desktop),
        (false, false) => Some(Way::Window),
    }
}

struct AntiCheatNotice {
    app_id: model::AppId,
    install_dir: PathBuf,
    args: client::LaunchArgs,
    skip_cloud: bool,
}

/// A shared game that waits for an answer, with who in the family plays it.
struct SharedCopyNotice {
    app_id: model::AppId,
    install_dir: PathBuf,
    args: client::LaunchArgs,
    playing: Vec<model::SteamId>,
}

/// A game that waits for an answer: it would start with new saves, and those of
/// an earlier installation are in another library.
struct OldSavesNotice {
    app_id: model::AppId,
    install_dir: PathBuf,
    args: client::LaunchArgs,
    from: PathBuf,
}

pub struct SteamApp {
    pub(crate) _rt: tokio::runtime::Runtime,
    pub client: Client,
    events: mpsc::Receiver<Event>,
    pub state: State,
    pub local: LocalState,
    /// The installed games with those that the limits of the account keep out of `local`.
    installed: Vec<model::InstalledGame>,
    pub(crate) parental: crate::parental::State,
    local_tx: mpsc::Sender<LocalState>,
    local_rx: mpsc::Receiver<LocalState>,
    pub registry: Registry,
    pub prefs: Prefs,
    pub saved: Vec<SavedAccount>,
    /// Aurora crashed the last time, and nobody was told yet.
    crashed: bool,
    /// First launch: the language picker is showing, with this one picked.
    pub ask_language: Option<i18n::Lang>,
    pub login: crate::login::LoginForm,
    pub toasts: Vec<Toast>,
    pub friend_filter: String,
    /// An open friend dialog (nickname, server info, remove, block) and the
    /// window it belongs to.
    pub friend_dialog: Option<(egui::ViewportId, crate::shell::FriendDialog)>,
    /// Back/forward navigation stacks of (page, arg).
    pub back: Vec<(String, Option<String>)>,
    pub forward: Vec<(String, Option<String>)>,
    pub current_arg: Option<String>,
    pub overlay: crate::overlay::Overlay,
    pub notes: crate::notes::SharedNotes,
    pub demo: bool,
    pub activate: Option<Activate>,
    /// Set by "Exit" so closing really quits instead of hiding to the tray.
    pub exiting: bool,
    /// Items in the Steam cart last time we heard (for "added" toasts).
    cart_count: Option<usize>,
    /// "A download is in progress, exit anyway?" is showing.
    pub(crate) confirm_exit: bool,
    /// The running game that this question is about too: Aurora wouldn't be
    /// there to send its saves.
    exit_games: Vec<model::AppId>,
    exit_looked: std::time::Instant,
    /// The answer of the look at them that goes on, see [`Self::look_at_games`].
    exit_look: Option<mpsc::Receiver<Vec<(model::AppId, bool)>>>,
    /// How moves have ended while nobody could read it, see [`put_by`].
    late_news: Vec<String>,
    pub(crate) exit_wait: Option<ExitWait>,
    /// What the computer is to do, until the system answers. `None`: it wasn't
    /// asked yet.
    power: Option<(Power, Option<mpsc::Receiver<Result<(), String>>>)>,
    /// "Start this game?" is showing, for a link of the web window.
    web_game: Option<(model::AppId, String)>,
    window_mode: Option<WindowMode>,
    /// The title the main window has: Hyprland finds it by that.
    window_title: &'static str,
    /// The smallest size of the main window that was asked for.
    least_size: [f32; 2],
    pub(crate) bigpicture: crate::bigpicture::BigPicture,
    /// Middle-click autoscroll, like a browser.
    autoscroll: crate::autoscroll::AutoScroll,
    /// When the last frame started (for the 60 fps cap).
    last_frame: Option<std::time::Instant>,
    /// A window size waiting to be centered once the monitor size is known.
    center_window: Option<[f32; 2]>,
    /// A window size asked for but not reached yet: (size, resizable, frames
    /// waited).
    pending_size: Option<([f32; 2], bool, u32)>,
    /// True once the current window mode has been clamped against `monitor_size`.
    monitor_clamped: bool,
    /// Last `ViewportCommand::IMEAllowed` state sent to suppress OS virtual keyboards while Aurora's OSK is active.
    last_ime_allowed: Option<bool>,
    pub tray: crate::tray::Tray,
    /// A game was started from the tray's menu: a question about it brings up
    /// the window, which may be open behind others.
    tray_game: bool,
    notifier: crate::notify::Notifier,
    /// Friends' states that arrive before this belong to the sign-in, not to
    /// something they just did.
    friends_settle: Option<std::time::Instant>,
    taskbar: crate::taskbar::Taskbar,
    flags: crate::builtin::settings::SharedFlags,
    pub friends_window: crate::friends_window::FriendsWindow,
    /// What the Steam interface remembers, outside of the built-in pages.
    pub steam: crate::steam::State,
    links: std::sync::mpsc::Receiver<crate::links::LinkRequest>,
    pub launch_popup: Option<crate::launch_popup::LaunchPopup>,
    anti_cheat_notices: VecDeque<AntiCheatNotice>,
    /// Games that wait until their license agreements are accepted.
    pub(crate) agreements: VecDeque<crate::agreement::Waiting>,
    /// Games that wait for Proton, a runtime or redistributables.
    pub(crate) tools_notices: VecDeque<crate::builtin::tools::Notice>,
    shared_copy_notices: VecDeque<SharedCopyNotice>,
    old_saves_notices: VecDeque<OldSavesNotice>,
    /// Links waiting for sign-in to finish.
    pending_links: Vec<String>,
    /// Main window is hidden in the tray.
    hidden: bool,
    tray_restore_retry_at: Option<std::time::Instant>,
    /// Started in the tray (`--tray`) and not settled there yet: until when a
    /// tray host may still show up.
    tray_start: Option<std::time::Instant>,
    pending_memory_trim: u8,
    applied_theme: Option<Theme>,
    applied_zoom: f32,
    pub themes: SharedThemeManager,
    pub library_layout: SharedLibraryLayout,
    resolved_snapshot: Option<themes::ResolvedTheme>,
    synced_revision: u64,
    preferences_revision: Option<u64>,
    applied_fonts_key: Option<String>,
    bg_tex: Option<(PathBuf, egui::TextureWrapMode, egui::TextureHandle)>,
    logo_tex: Option<(PathBuf, egui::TextureWrapMode, egui::TextureHandle)>,
    last_hot_reload_check: f64,
    native_appearance: Option<themes::native::NativeAppearanceWatcher>,
    applied_native_artwork: Option<Arc<ui::native_style::NativeControlArtwork>>,
}

impl SteamApp {
    pub fn new(cc: &eframe::CreationContext<'_>, link: Option<String>) -> Self {
        egui_extras::install_image_loaders(&cc.egui_ctx);
        // Subpixel text on Linux unless turned off (e.g. for a BGR or rotated
        // screen). Other systems keep grayscale text: only Linux gets the
        // per-channel blending (see vendor/egui_glow).
        ui::install_fonts_with(&cc.egui_ctx, lcd_subpixel_enabled(&Theme::default()));
        let mut prefs: Prefs = cc.storage.and_then(|s| eframe::get_value(s, "prefs")).unwrap_or_default();
        prefs.overlay_keys = prefs.overlay_keys.checked();
        crate::overlay_keys::set(prefs.overlay_keys);
        let cfg_dir = client::store::config_dir();
        let mut theme_manager = themes::ThemeManager::new(cfg_dir.join("themes"), cfg_dir.join("theme-data"));
        match theme_manager.sync_bundled_themes() {
            Ok(report) => {
                if !report.installed.is_empty() || !report.updated.is_empty() {
                    tracing::info!(
                        installed = ?report.installed,
                        updated = ?report.updated,
                        "synced bundled themes"
                    );
                }
            }
            Err(e) => tracing::warn!("sync bundled themes: {e}"),
        }
        theme_manager.scan();
        let mut last_error = None;
        if let Some(id) = prefs.active_theme_id.as_deref() {
            if let Err(e) = theme_manager.activate(Some(id)) {
                tracing::warn!("activate theme '{id}': {e}");
                last_error = Some(e.to_string());
            }
        }
        let initial_lib_nodes = theme_manager
            .resolved
            .as_ref()
            .map(|r| r.layout.library.clone())
            .unwrap_or_default();
        let initial_snapshot = theme_manager.resolved.as_ref().map(snapshot_resolved);
        prefs.theme = theme_manager
            .resolved
            .as_ref()
            .map(|r| r.theme.clone())
            .unwrap_or_else(Theme::default);
        let themes = Arc::new(Mutex::new(ThemeState {
            manager: theme_manager,
            hot_reload: prefs.hot_reload_themes,
            last_error,
            dirty: true,
            revision: 1,
        }));
        let library_layout = Arc::new(Mutex::new(initial_lib_nodes));
        // First launch (nothing chosen anywhere yet): ask before sign-in.
        let first_launch = !use_language(&prefs) && !prefs.language_asked;
        let ask_language = first_launch.then(i18n::language);

        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(3)
            .enable_all()
            .build()
            .expect("tokio runtime");
        // Pictures come from the disk cache when possible (added after the
        // standard loaders, so it's asked first).
        crate::image_cache::ImageCache::install(&cc.egui_ctx, rt.handle().clone());
        crate::builtin::chat_cards::init(rt.handle().clone());
        // Store pages and game news, saved next to the pictures.
        store::disk::init(crate::image_cache::dir().with_file_name("pages"));
        // `--no-local`: don't read this PC's Steam library (clean demo screenshots).
        let local = if std::env::args().any(|a| a == "--no-local") {
            LocalState::default()
        } else {
            local::load(None).unwrap_or_else(|e| {
                tracing::warn!("local Steam library: {e}");
                LocalState::default()
            })
        };

        let demo = std::env::args().any(|a| a == "--demo");
        let (tx, events) = mpsc::channel();
        let repaint = cc.egui_ctx.clone();
        let sink: client::Sink = Arc::new(move |e| {
            let _ = tx.send(e);
            repaint.request_repaint_of(egui::ViewportId::ROOT);
            repaint.request_repaint_of(egui::ViewportId::from_hash_of("friends-window"));
            repaint.request_repaint_of(crate::steam::chat::window_id());
        });
        let client = if demo {
            crate::demo::spawn(rt.handle(), &local, sink)
        } else {
            let c = Client::spawn(rt.handle(), sink);
            let wake = cc.egui_ctx.clone();
            client::set_front_probe(crate::overlay::in_front, move || wake.request_repaint_of(egui::ViewportId::ROOT));
            client::set_startup_status(prefs.startup_status);
            // Tell the session the setting before it signs in and would otherwise
            // resume saved downloads on its own.
            c.send(Command::SetAutoDownloads(prefs.auto_updates));
            // Before anything can start a game whose files are in two places.
            c.send(Command::SettleMoves { libraries: local.libraries.clone() });
            c
        };

        let flags = std::sync::Arc::new(std::sync::Mutex::new(crate::builtin::settings::AppFlags {
            close_to_tray: prefs.close_to_tray,
            system_title_bar: prefs.system_title_bar,
            web_pages: prefs.web_pages,
            ask_account: prefs.ask_account,
            bigpicture_start: prefs.bigpicture_start,
            auto_updates: prefs.auto_updates,
            cloud: prefs.cloud,
            toast_messages: prefs.toast_messages,
            toast_notifications: prefs.toast_notifications,
            notify_friend_game: prefs.notify_friend_game,
            notify_friend_online: prefs.notify_friend_online,
            notify_download: prefs.notify_download,
            scroll_speed: prefs.scroll_speed,
            smooth_scroll: prefs.smooth_scroll,
            cap_fps: prefs.cap_fps,
            still_room_effects: prefs.still_room_effects,
            startup_status: prefs.startup_status,
            drm_host_ack: prefs.drm_host_ack,
            overlay_enabled: prefs.overlay_enabled,
            overlay_keys: prefs.overlay_keys,
            fps_counter: prefs.fps_counter,
            fps_high_contrast: prefs.fps_high_contrast,
            show_whats_new: prefs.show_whats_new,
            steam_profile_ui: prefs.steam_profile_ui,
        }));
        cc.egui_ctx.add_plugin(crate::steam::settings_window::Wheel::new(flags.clone()));
        cc.egui_ctx.add_plugin(crate::voice_keys::VoiceKeys::default());
        client::set_proton_override(prefs.proton_override.clone());
        client::set_app_protons(prefs.proton_per_app.clone());
        client::set_anti_cheat_acknowledged(prefs.anti_cheat_acknowledged.clone());
        client::set_gameplay_downloads(prefs.gameplay_downloads);
        client::set_controller_settings(prefs.controller.clone());
        client::set_app_bindings(prefs.controller_bindings.clone());
        #[cfg(not(windows))]
        client::shaders::set_precompile(prefs.precompile_shaders);
        if !demo {
            crate::music::player().load(client::store::config_dir().join("music.json"));
        }
        let notes = if demo { Default::default() } else { crate::notes::Notes::in_folder(client::store::config_dir().join("notes")) };
        let notes = Arc::new(Mutex::new(notes));
        let mut registry = crate::builtin::registry(rt.handle().clone(), cc.egui_ctx.clone(), flags.clone(), themes.clone(), library_layout.clone(), notes.clone());
        for id in &prefs.disabled {
            registry.set_enabled(id, false);
        }
        for (id, data) in &prefs.ext_data {
            registry.load(id, data);
        }

        let saved = client::store::load();
        crate::diagnostics::hide(saved.iter().flat_map(|a| [a.account_name.clone(), a.persona_name.clone(), model::account_id(a.steam_id).to_string()]));
        if let Some(gl) = &cc.gl {
            crate::diagnostics::note_graphics(gl);
        }
        // Someone who already signed in here has used the app before.
        let ask_language = ask_language.filter(|_| saved.is_empty());
        let mut auto_account = None;
        if !demo {
            if let Some(acc) = prefs.auto_login.as_ref().filter(|_| !prefs.ask_account && !std::env::args().any(|a| a == "--no-auto-login")) {
                if saved.iter().any(|s| &s.account_name == acc) {
                    auto_account = Some(acc.clone());
                    // Offline mode sticks across restarts until "Go online".
                    client.send(if prefs.wants_offline { Command::StartOffline { account: acc.clone() } } else { Command::LoginSaved { account: acc.clone() } });
                }
            }
        }

        let overlay = crate::overlay::Overlay::new(&cc.egui_ctx);
        let mut bigpicture = crate::bigpicture::BigPicture::new(&cc.egui_ctx);
        let desktop_flag = crate::links::desktop_requested(std::env::args().skip(1));
        let auto_deck_bp = bigpicture.system.is_steam_deck() && !prefs.bigpicture_start_explicit && !desktop_flag;
        if auto_deck_bp {
            // The switch in the settings shows what happens.
            prefs.bigpicture_start = true;
            flags.lock().unwrap().bigpicture_start = true;
        }
        if (prefs.bigpicture_start || auto_deck_bp) && !bigpicture.active && !desktop_flag {
            bigpicture.enter(&cc.egui_ctx);
        }
        // Without an account that signs in by itself, the window has to show.
        let start_in_tray = std::env::args().any(|a| a == crate::tray::START_ARG) && !bigpicture.active && (demo || auto_account.is_some());
        if start_in_tray {
            cc.egui_ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
        }
        let (local_tx, local_rx) = mpsc::channel();
        let tray = crate::tray::Tray::new(cc, start_in_tray);
        let mut app = Self {
            _rt: rt,
            client,
            events,
            state: State::default(),
            installed: local.games.clone(),
            local,
            parental: Default::default(),
            local_tx,
            local_rx,
            registry,
            prefs,
            saved,
            ask_language,
            login: Default::default(),
            toasts: Vec::new(),
            friend_filter: String::new(),
            friend_dialog: None,
            back: Vec::new(),
            forward: Vec::new(),
            current_arg: None,
            overlay,
            notes,
            demo,
            activate: None,
            exiting: false,
            cart_count: None,
            confirm_exit: false,
            tray_game: false,
            exit_games: Vec::new(),
            exit_looked: std::time::Instant::now(),
            exit_look: None,
            late_news: Vec::new(),
            exit_wait: None,
            power: None,
            web_game: None,
            window_mode: None,
            window_title: i18n::BRAND,
            least_size: [0.0; 2],
            bigpicture,
            autoscroll: Default::default(),
            last_frame: None,
            center_window: None,
            pending_size: None,
            monitor_clamped: false,
            last_ime_allowed: None,
            notifier: crate::notify::Notifier::new(tray.sender(), cc.egui_ctx.clone()),
            friends_settle: None,
            tray,
            taskbar: crate::taskbar::Taskbar::new(cc),
            flags,
            friends_window: Default::default(),
            steam: Default::default(),
            // `--separate` leaves the links to the copy that holds the lock.
            links: if std::env::args().any(|a| a == "--separate") { mpsc::channel().1 } else { crate::links::listen(cc.egui_ctx.clone()) },
            launch_popup: None,
            anti_cheat_notices: VecDeque::new(),
            tools_notices: VecDeque::new(),
            shared_copy_notices: VecDeque::new(),
            old_saves_notices: VecDeque::new(),
            agreements: VecDeque::new(),
            pending_links: link.into_iter().collect(),
            hidden: start_in_tray,
            tray_restore_retry_at: None,
            crashed: !demo && crate::diagnostics::crashed_before(),
            tray_start: start_in_tray.then(|| std::time::Instant::now() + TRAY_HOST_WAIT),
            pending_memory_trim: 0,
            applied_theme: None,
            applied_zoom: 0.0,
            themes,
            library_layout,
            resolved_snapshot: initial_snapshot,
            synced_revision: 0,
            preferences_revision: None,
            applied_fonts_key: Some(format!("{:?}", ui::theme::WeightPreset::Heavy)),
            bg_tex: None,
            logo_tex: None,
            last_hot_reload_check: 0.0,
            native_appearance: None,
            applied_native_artwork: None,
        };
        // `--page=inventory --arg=listings`: open a page at startup (handy with --demo).
        let flag = |name: &str| std::env::args().find_map(|a| a.strip_prefix(&format!("--{name}=")).map(String::from));
        if let Some(page) = flag("page") {
            app.go(page, flag("arg"));
        }
        app.login.signing_in = auto_account;
        // `--overlay` opens the Shift+Tab overlay right away (for previews).
        // `--friends` opens the Friends & Chat window right away (for previews).
        if std::env::args().any(|a| a == "--friends") {
            app.friends_window.open = true;
        }
        // `--tray-menu` opens the tray menu near the screen corner (previews).
        if std::env::args().any(|a| a == "--tray-menu") {
            app.tray.open_menu(egui::pos2(900.0, 700.0));
        }
        if std::env::args().any(|a| a == "--overlay") {
            if demo {
                // A pretend running game, so the preview has an overview.
                app.overlay.game_started(1145360, false);
            }
            app.overlay.open = true;
        }
        app
    }

    pub fn toast(&mut self, now: f64, title: impl Into<String>, body: impl Into<String>) {
        self.toast_about(now, title.into(), body.into(), News::Text);
    }

    fn toast_about(&mut self, now: f64, title: String, body: String, news: News) {
        let serial = self.toasts.last().map_or(0, |t| t.serial + 1);
        Toast { title, body, since: now, until: now + Toast::TIME, news, serial }.add(&mut self.toasts, ui::steam(&self.prefs.theme));
    }

    /// A pop-up in the window, or one of the desktop while the window is hidden.
    /// In a game with Aurora's overlay, the overlay shows the pop-up.
    pub(crate) fn alert(&mut self, now: f64, hidden: bool, title: String, body: String, open: TrayCmd, news: News) {
        let about = match open {
            TrayCmd::Chat(ChatTarget::Friend(id)) => Some(crate::notify::About::Chat(id)),
            TrayCmd::Chat(ChatTarget::Group(id)) => Some(crate::notify::About::GroupChat(id)),
            _ => None,
        };
        let notice = crate::notify::Notice { title: title.clone(), body: body.clone(), open, about };
        if !(hidden && self.overlay.ingame.is_none() && self.notifier.send(notice)) {
            self.toast_about(now, title, body, news);
        }
    }

    /// What the window shows by itself, and is worth a notification without it.
    /// Steam has a pop-up for it either way, so in its interface a window that
    /// is not `hidden` shows one too. Called before the event changes the state.
    fn notify(&mut self, now: f64, hidden: bool, e: &Event) {
        use crate::notify::{About, FriendNews, Notice, friend_news};
        let ingame = self.overlay.ingame.is_some();
        let mut notices = Vec::new();
        match e {
            Event::Personas(list) if !self.quiet() && self.friends_settle.is_none_or(|at| std::time::Instant::now() >= at) => {
                for p in list.iter().filter(|p| self.state.friends.get(&p.steam_id) == Some(&model::Relationship::Friend)) {
                    let name = p.display_name();
                    let news = friend_news(self.state.personas.get(&p.steam_id), p, self.prefs.notify_friend_online, self.prefs.notify_friend_game);
                    let kind = |news| News::Friend(p.steam_id, news);
                    match news {
                        Some(news @ FriendNews::CameOnline) => notices.push((Notice { title: i18n::t!("{name} came online", name = name), body: String::new(), open: TrayCmd::Friends, about: Some(About::Friend(p.steam_id)) }, kind(news))),
                        Some(news @ FriendNews::Plays(app)) => {
                            let game = app.and_then(|id| self.state.app_name(id)).or(p.game_name.as_deref());
                            // Its name may still be on the way from Steam.
                            let body = game.map_or_else(|| i18n::t!("In game").to_string(), |game| i18n::t!("Playing {game}", game = game));
                            notices.push((Notice { title: name, body, open: TrayCmd::Friends, about: Some(About::Friend(p.steam_id)) }, kind(news)));
                        }
                        None => {}
                    }
                }
            }
            // The library tells of a tool in the window.
            Event::DownloadFinished { app_id, result: Ok(_) }
                if self.prefs.notify_download && (hidden && !ingame || !self.state.apps.as_ref().and_then(|a| a.get(app_id)).is_some_and(client::tools::is_tool)) =>
            {
                let title = self.state.app_name(*app_id).unwrap_or(i18n::BRAND).to_string();
                notices.push((Notice { title, body: i18n::t!("Download finished").to_string(), open: TrayCmd::Page("downloads"), about: None }, News::Download(*app_id)));
            }
            _ => {}
        }
        for (notice, news) in notices {
            match way(&news, ingame, hidden, ui::steam(&self.prefs.theme)) {
                Some(Way::Desktop) => _ = self.notifier.send(notice),
                Some(Way::Window) => self.toast_about(now, notice.title, notice.body, news),
                None => {}
            }
        }
    }

    fn set_local(&mut self, local: LocalState) {
        self.installed = local.games.clone();
        self.local = local;
        self.show_installed();
    }

    /// Games that the limits of the account close are nowhere to be seen, as in Steam.
    pub(crate) fn show_installed(&mut self) {
        self.local.games = self.installed.iter().filter(|g| !self.state.hides(g.app_id)).cloned().collect();
    }

    /// The page on screen is closed: back to the library, as in Steam.
    pub(crate) fn leave_page(&mut self) {
        self.go("library".into(), None);
    }

    /// Friends and chats are closed.
    pub(crate) fn close_friends(&mut self) {
        self.friends_window.open = false;
        self.friends_window.chat = None;
        self.steam.chat.forget_account();
        self.friend_dialog = None;
    }

    fn reload_local_async(&self, ctx: &egui::Context) {
        let root = self.local.steam_root.clone();
        let tx = self.local_tx.clone();
        let ctx = ctx.clone();
        self._rt.spawn_blocking(move || {
            if let Ok(l) = local::load(Some(root)) {
                let _ = tx.send(l);
                ctx.request_repaint_of(egui::ViewportId::ROOT);
            }
        });
    }

    /// Whether the friends window, or the one with the chats, has this chat in front.
    fn chat_window_shows(&self, ctx: &egui::Context, target: ChatTarget) -> bool {
        // In the Steam interface the chats stay open in a window without the list,
        // so what counts is whether the player looks at it. It is not there while
        // Big Picture covers the screen.
        let shown = if ui::steam(&self.prefs.theme) { !self.bigpicture.active && self.steam.chat.reads(ctx) } else { self.friends_window.open };
        shown && self.friends_window.chat == Some(target)
    }

    /// "Do Not Disturb" from the menu of one's own state. Only the Steam
    /// interface has that menu, so it does not count in another.
    pub(crate) fn do_not_disturb(&self) -> bool {
        self.prefs.steam_friends.do_not_disturb && ui::steam(&self.prefs.theme)
    }

    /// No pop-ups of friends: they are not wanted, or not allowed.
    fn quiet(&self) -> bool {
        self.do_not_disturb() || self.state.closed(model::parental::Feature::Friends)
    }

    pub(crate) fn drain_events(&mut self, ctx: &egui::Context, actions: &mut Vec<Action>) {
        while let Ok(l) = self.local_rx.try_recv() {
            self.set_local(l);
            crate::builtin::tools::changed(ctx);
        }
        let now = ctx.input(|i| i.time);
        // shortcut: Wayland doesn't say that a window is minimized or on another
        // workspace, so the pop-ups stay in it there; when winit tells, add it here.
        let hidden = self.hidden || ctx.input(|i| i.viewport().minimized == Some(true));
        while let Ok(e) = self.events.try_recv() {
            if matches!(e, Event::Apps(_) | Event::SteamTools(_) | Event::DownloadFinished { .. } | Event::ToolRemoved { .. } | Event::MoveFinished { .. }) {
                crate::builtin::tools::changed(ctx);
            }
            // Which of the installed apps are soundtracks is known only now, and
            // with it where the files of those are.
            let elsewhere = |id| self.local.installed(id).is_some_and(|g| local::installed_in(&g.library, id).is_some_and(|now| now.install_dir != g.install_dir));
            if let Event::Apps(apps) = &e && apps.iter().any(|a| a.kind == "music" && elsewhere(a.app_id)) {
                self.reload_local_async(ctx);
            }
            // Toast-worthy things are decided before state changes.
            if let Event::Message(m) = &e {
                let open = (!hidden && self.prefs.page == "community" && self.current_arg.as_deref() == Some(&m.friend.to_string()))
                    || self.chat_window_shows(ctx, ChatTarget::Friend(m.friend));
                if m.from != self.state.steam_id && !open && self.prefs.toast_messages && !self.quiet() {
                    let name = self.state.persona(m.from).name;
                    let body = match &m.invite {
                        Some(invite) if m.text.is_empty() => crate::steam::game_invite::notice(&self.state, invite, m.from, &name),
                        _ => crate::builtin::chat_render::toast_preview(&m.raw, &m.text, &m.media, &name),
                    };
                    let to = ChatTarget::Friend(m.friend);
                    let news = News::Message { from: m.from, to, text: body.clone() };
                    self.alert(now, hidden, name, body, TrayCmd::Chat(to), news);
                }
            }
            if let Event::GroupMessage(m) = &e {
                let open_main = !hidden && self.prefs.page == "community"
                    && self
                        .current_arg
                        .as_deref()
                        .and_then(|s| s.strip_prefix("group:"))
                        .is_some_and(|rest| rest.split(':').next().and_then(|g| g.parse::<u64>().ok()) == Some(m.group_id));
                let open_fw = self.chat_window_shows(ctx, ChatTarget::Group(m.group_id));
                if m.from != self.state.steam_id && m.server_msg.is_none() && !open_main && !open_fw && self.prefs.toast_messages && !self.quiet() {
                    if let Some(g) = self.state.chat_groups.get(&m.group_id) {
                        if g.notifies(m) && !self.state.is_blocked(m.from) {
                            let group_name = self.state.group_display_name(g);
                            let sender = self.state.persona(m.from).display_name();
                            let (preview, text) = match &m.invite {
                                Some(invite) if m.text.is_empty() => {
                                    let notice = crate::steam::game_invite::notice(&self.state, invite, m.from, &group_name);
                                    (notice.clone(), notice)
                                }
                                _ => (
                                    crate::builtin::chat_render::toast_preview(&m.raw, &m.text, &m.media, &sender),
                                    crate::builtin::chat_render::group_preview(&m.raw, &m.text, &m.media, &sender),
                                ),
                            };
                            let to = ChatTarget::Group(m.group_id);
                            let news = News::Message { from: m.from, to, text: preview };
                            self.alert(now, hidden, group_name, text, TrayCmd::Chat(to), news);
                        }
                    }
                }
            }
            let put_out = put_out(&self.state, &e);
            if let (Event::NotificationsArrived(list), true) = (&e, self.prefs.toast_notifications) {
                let wanted: Vec<_> = list.iter().filter(|n| !n.read && self.state.wants_toast(n)).take(3).collect();
                for n in wanted {
                    let (_, text) = crate::shell::notification_text(&self.state, n);
                    self.alert(now, hidden, i18n::tr_dyn("Notification"), text, TrayCmd::Show, News::Steam(Box::new(n.clone())));
                }
            }
            if hidden || ui::steam(&self.prefs.theme) {
                self.notify(now, hidden, &e);
            }
            crate::offline_ui::on_event(self, &e, now);
            crate::agreement::on_event(self, &e);
            crate::parental::on_event(self, &e, now, hidden);
            crate::steam::launch_choice::on_event(self, &e);
            if other_account(&self.state, &e) {
                self.steam.friends.forget_account();
                self.steam.chat.forget_account();
                self.friends_window.forget_account();
                self.overlay.forget_account();
                self.friend_dialog = None;
                crate::music::player().forget_account();
                // At the start nobody was signed in: a link may have led to a page already.
                if self.state.steam_id != 0 {
                    self.forget_way();
                }
            }
            if let Event::ProfileUrlResolved { vanity, result: Ok(id) } = &e {
                crate::links::learn_name(vanity, *id);
            }
            self.state.apply(&e);
            if matches!(e, Event::Apps(_)) && self.state.parental.enabled() {
                self.show_installed();
            }
            if matches!(e, Event::Parental(_)) {
                self.limit_links();
            }
            let nameless = crate::steam::game_invite::nameless(&self.state, &e);
            if !nameless.is_empty() {
                self.client.send(Command::NameApps(nameless));
            }
            // A message of somebody who is blocked is read as it comes, also for Steam.
            if let Event::GroupMessage(m) = &e && self.state.is_blocked(m.from) && self.state.chat_groups.get(&m.group_id).and_then(|g| g.channel(m.chat_id)).is_some_and(|c| c.unread_badge() == 0) {
                self.client.send(Command::AckGroupMessage { group_id: m.group_id, chat_id: m.chat_id, timestamp: m.time as u32 });
            }
            if let Event::Message(m) = &e && self.chat_window_shows(ctx, ChatTarget::Friend(m.friend)) {
                // Read as it comes, or the list would show it as unread for a frame.
                self.state.unread.remove(&m.friend);
            }
            match &e {
                Event::LoggedIn { account, steam_id } => {
                    crate::diagnostics::hide([account.clone(), model::account_id(*steam_id).to_string()]);
                    if std::mem::take(&mut self.crashed) {
                        let body = if ui::steam(&self.prefs.theme) { i18n::t!("Help > System Report shows what is known about it.") } else { i18n::t!("Settings > About has a report about it.") };
                        self.toast(now, i18n::t!("Aurora crashed the last time"), body);
                    }
                    // Also after a lost connection, when some messages were missed.
                    self.steam.chat.load_again(&self.client);
                    self.friends_settle = Some(std::time::Instant::now() + FRIENDS_SETTLE);
                    if !self.demo {
                        self.prefs.auto_login = Some(account.clone());
                    } else if std::env::args().any(|a| a == "--music") {
                        crate::demo::play_music();
                    }
                    if self.login.not_kept() {
                        self.prefs.auto_login = None;
                        self.client.send(Command::ForgetAccount { account: account.clone() });
                    }
                    self.login = Default::default();
                }
                Event::LoggedOut { reason } => {
                    self.anti_cheat_notices.clear();
                    self.tools_notices.clear();
                    self.shared_copy_notices.clear();
                    self.old_saves_notices.clear();
                    self.agreements.clear();
                    self.steam.launch_choices.clear();
                    // Questions of the session that is over.
                    crate::steam::menus::stay(ctx);
                    self.activate = None;
                    self.web_game = None;
                    if !self.bigpicture.system.is_steam_deck() {
                        self.bigpicture.leave(ctx);
                    }
                    self.window_mode = None;
                    self.monitor_clamped = false;
                    if reason == "Logged out" {
                        self.prefs.auto_login = None;
                    }
                    self.saved = client::store::load();
                }
                // Store actions that failed (they used to be silent).
                Event::StoreError(e) => self.toast(now, i18n::tr_dyn(e), ""),
                // Additions show in the store's "Added to your cart!" popup.
                Event::Cart(lines) => {
                    self.cart_count = Some(lines.len());
                }
                Event::LoginFailed(msg) => {
                    self.prefs.auto_login = None;
                    self.saved = client::store::load();
                    let account = self.login.signing_in.clone();
                    self.login.on_failed(msg);
                    if ui::steam(&self.prefs.theme) && let Some(account) = account {
                        crate::steam::login::saved_failed(self, account, msg);
                    }
                }
                Event::AccountInfo { persona_name, .. } => {
                    crate::diagnostics::hide([persona_name.clone()]);
                    self.saved = client::store::load();
                }
                Event::GroupJoined(gid) => {
                    if !crate::steam::chat::open(self, ctx, ChatTarget::Group(*gid)) && self.friends_window.open {
                        self.friends_window.chat = Some(crate::builtin::group_chat::ChatTarget::Group(*gid));
                        self.friends_window.group_ui.chat_id = None;
                    }
                }
                Event::ChatGroupRemoved { group_id: gid, .. } => {
                    if self.friends_window.chat == Some(crate::builtin::group_chat::ChatTarget::Group(*gid)) {
                        self.friends_window.chat = None;
                        self.friends_window.group_ui.chat_id = None;
                    }
                }
                Event::AntiCheatWarning { app_id, install_dir, args, skip_cloud } => {
                    if !self.prefs.anti_cheat_acknowledged.contains(app_id)
                        && !self.anti_cheat_notices.iter().any(|notice| notice.app_id == *app_id)
                    {
                        self.anti_cheat_notices.push_back(AntiCheatNotice {
                            app_id: *app_id,
                            install_dir: install_dir.clone(),
                            args: args.clone(),
                            skip_cloud: *skip_cloud,
                        });
                    }
                }
                Event::ToolsMissing { app_id, install_dir, args, skip_cloud, missing } => {
                    if !self.tools_notices.iter().any(|notice| notice.app_id == *app_id) {
                        self.tools_notices.push_back(crate::builtin::tools::Notice {
                            app_id: *app_id,
                            install_dir: install_dir.clone(),
                            args: args.clone(),
                            skip_cloud: *skip_cloud,
                            missing: missing.clone(),
                        });
                    }
                }
                Event::SharedCopyInUse { app_id, install_dir, args, playing } => {
                    if !self.shared_copy_notices.iter().any(|notice| notice.app_id == *app_id) {
                        self.shared_copy_notices.push_back(SharedCopyNotice {
                            app_id: *app_id,
                            install_dir: install_dir.clone(),
                            args: args.clone(),
                            playing: playing.clone(),
                        });
                    }
                }
                Event::SavesElsewhere { app_id, install_dir, args, from } => {
                    if !self.old_saves_notices.iter().any(|notice| notice.app_id == *app_id) {
                        self.old_saves_notices.push_back(OldSavesNotice { app_id: *app_id, install_dir: install_dir.clone(), args: args.clone(), from: from.clone() });
                    }
                }
                Event::SavesBrought { app_id, install_dir, args } => self.client.send(Command::Launch { app_id: *app_id, install_dir: install_dir.clone(), args: args.clone() }),
                Event::ToolRemoved { app_id, result } => {
                    let name = self.state.app_name(*app_id).unwrap_or_default().to_string();
                    match result {
                        Ok(()) => self.toast(now, i18n::t!("{name} is uninstalled", name = name), ""),
                        Err(e) => self.toast(now, i18n::t!("{name} wasn't uninstalled", name = name), i18n::tr_dyn(e)),
                    }
                }
                Event::GameStarted { app_id } => {
                    crate::music::player().game_started();
                    self.tray_game = false;
                    self.overlay.game_started(*app_id, client::app_overlay_enabled(*app_id));
                    if let Some(p) = self.launch_popup.as_mut().filter(|p| p.app_id == *app_id) {
                        p.stage = crate::launch_popup::Stage::Running(now);
                    }
                }
                Event::LaunchCancelled { app_id } => crate::launch_popup::answered(&mut self.launch_popup, now, *app_id, false),
                Event::GameStopped { .. } => {
                    self.overlay.game_stopped(ctx);
                    self.reload_local_async(ctx);
                }
                Event::GameOverlay { app_id, dialog, target } => {
                    self.handle_game_overlay(ctx, *app_id, dialog, target, actions);
                }
                Event::AchievementUnlocks { app_id, since, achievements } => {
                    self.overlay.achievement_unlocked(*app_id, *since, achievements);
                }
                Event::GameAchievementsUnlocked { app_id, achievements } => {
                    if self.prefs.toast_notifications && client::app_overlay_enabled(*app_id) {
                        self.overlay.game_achievements_unlocked(*app_id, achievements);
                    }
                }
                Event::ControllerLayoutRoute { app_id, enabled } => {
                    self.overlay.set_controller_route(*app_id, *enabled);
                }
                Event::ControllerLayoutApplied { app_id, source } => {
                    self.overlay.set_controller_applied(*app_id, source.clone());
                }
                Event::GroupChanged { .. } | Event::GroupPictureSet { .. } | Event::GroupLinkMade { .. } => crate::steam::group_settings::answered(self, ctx, now, &e),
                Event::MoveFinished { .. } | Event::RestoreFinished { result: Ok(_), .. } => {
                    if let Ok(l) = local::load(Some(self.local.steam_root.clone())) {
                        self.set_local(l);
                    }
                }
                Event::Error(msg) => {
                    match self.launch_popup.as_mut().filter(|p| matches!(p.stage, crate::launch_popup::Stage::Launching)) {
                        Some(p) => p.stage = crate::launch_popup::Stage::Failed(msg.clone()),
                        None => self.toast(now, i18n::t!("Something went wrong"), i18n::tr_dyn(msg)),
                    }
                }
                // A session has begun, which knows nothing yet.
                Event::Voice(VoiceEvent::Ready(_)) => self.steam.voice.told = None,
                Event::Voice(VoiceEvent::Line { friend, line: CallLine::Calls, .. }) => {
                    let name = self.state.persona(*friend).display_name();
                    self.alert(now, hidden, name, i18n::t!("Voice Chat Request").into(), TrayCmd::Chat(ChatTarget::Friend(*friend)), News::Call(*friend));
                    crate::steam::chat::ring(self, ctx, *friend);
                }
                Event::Voice(VoiceEvent::Problem(why) | VoiceEvent::Ended(CallEnd::Failed(why))) => self.toast(now, i18n::t!("Voice"), i18n::tr_dyn(why)),
                Event::Voice(VoiceEvent::Ended(CallEnd::Idle)) => crate::steam::voice::left(self, now),
                Event::HandOverFailed { errand, error } => {
                    let why = i18n::tr_dyn(error);
                    if let client::Errand::RemotePlay(path) = errand {
                        crate::steam::game_invite::refused(ctx, path, why.clone());
                    }
                    self.toast(now, i18n::t!("Something went wrong"), why);
                }
                Event::WebLink(url) => {
                    if url.starts_with("steam://") {
                        let run = |g: &&model::InstalledGame| crate::links::parse(url) == Some(crate::links::Link::Run(g.app_id));
                        match self.local.games.iter().find(run) {
                            // The click may have been meant for something else on the page.
                            Some(game) => self.web_game = Some((game.app_id, game.name.clone())),
                            None => self.pending_links.push(url.clone()),
                        }
                        self.steam.settings.to_main = true;
                    } else {
                        crate::links::open_in_browser(url);
                        // The question is in the main window, and the click may have been in another.
                        let behind = ctx.input_for(egui::ViewportId::ROOT, |i| i.viewport().focused == Some(false));
                        self.steam.settings.to_main |= crate::links::has_refused() && !self.overlay.is_visible() && (self.hidden || behind);
                    }
                }
                Event::WebBeside(url) => _ = crate::links::open_in_window(url),
                Event::WebPageFailed(url) => {
                    crate::links::open_in_browser(url);
                    if !crate::links::has_refused() {
                        self.toast(now, i18n::t!("Opened in your browser"), i18n::t!("Aurora could not show this page in its own window."));
                    }
                }
                Event::MaybePaid => self.client.send(Command::MaybePaid),
                Event::WebWindowClosed => self.client.send(Command::WebPageLeft { profiles: vec![self.state.steam_id], language: i18n::language().steam_name().into() }),
                Event::WebPageWaits => self.toast(now, i18n::t!("Opening Steam's website…"), i18n::t!("Aurora is waiting for Steam to sign the page in.")),
                Event::WebWindowToFront { pid, title } => {
                    #[cfg(target_os = "linux")]
                    if crate::hyprland::is_available()
                        && let Err(e) = crate::hyprland::bring_to_front(*pid, title)
                    {
                        tracing::warn!("web window: {e}");
                    }
                    // shortcut: on other Wayland desktops it may stay behind. That needs a token of `Frame::request_activation_token` for the helper.
                    let _ = (pid, title);
                }
                Event::ChatUpload { id, state } if *state != client::ChatUpload::Running => {
                    if let (Some(name), client::ChatUpload::Failed(why)) = (crate::builtin::chat_outgoing::ended(*id), state) {
                        self.toast(now, i18n::t!("Couldn't upload {name}", name = name), i18n::tr_dyn(why));
                    }
                }
                Event::TradeOfferUrl(Err(msg)) => {
                    self.toast(now, i18n::t!("Couldn't get the trade offer URL"), i18n::tr_dyn(msg));
                }
                Event::KeyActivated(r) => {
                    if let Some(a) = &mut self.activate {
                        a.busy = false;
                        a.result = Some(r.clone());
                    }
                    // Not a status we don't know yet: it would replace the saved one.
                    if let Some(state) = self.state.me().map(|m| m.state).filter(|s| r.is_ok() && *s != model::PersonaState::Offline) {
                        self.client.send(Command::SetPersonaState(state));
                    }
                }
                _ => {}
            }
            if let Some((title, text)) = put_out && !self.state.closed(model::parental::Feature::Friends) && !crate::steam::chat::tell(self, ctx, title, &text) {
                self.alert(now, hidden, title.into(), text, TrayCmd::Friends, News::Text);
            }
            let env = Env {
                state: &self.state,
                local: &self.local,
                theme: &self.prefs.theme,
                zoom: self.prefs.zoom,
                client: &self.client,
                actions: &mut *actions,
            };
            let before = env.actions.len();
            self.registry.broadcast(&e, env);
            // One that was cut off is settled at the start, before the sign-in.
            let away = hidden && self.overlay.ingame.is_none();
            if matches!(e, Event::MoveFinished { .. }) && (away || self.state.phase != Phase::LoggedIn) {
                let notice = |text: &str| crate::notify::Notice { title: i18n::BRAND.into(), body: text.into(), open: TrayCmd::Show, about: None };
                self.late_news.extend(put_by(actions, before, |text| away && self.notifier.send(notice(text))));
            }
            self.bigpicture.on_event(&e, &self.client, self.state.steam_id, actions);
        }
        self.limit_links();
        self.place_web_pages();
    }

    /// The limits of the account hold for every link, also for one that has started Aurora
    /// and opens before the first frame.
    fn limit_links(&self) {
        crate::links::limit(self.state.parental.enabled().then(|| (self.state.parental.clone(), self.state.steam_id)));
    }

    /// Where pages of Steam's website open now.
    fn place_web_pages(&mut self) {
        let choice = self.flags.lock().unwrap().web_pages;
        let online = self.state.phase == Phase::LoggedIn && self.state.link == client::Link::Online;
        crate::links::use_web_window(Some(&self.client).filter(|_| cfg!(target_os = "linux") && choice != WebPages::Browser && online));
        let main = ui::steam(&self.prefs.theme) && !self.bigpicture.active && !self.overlay.is_visible() && crate::steam::web_page::can_show(self);
        crate::links::use_web(Web { choice, main, me: self.state.steam_id });
    }

    /// What the Steam interface opens in a window of its own instead of a page.
    fn own_window(&mut self, page: &str, arg: Option<&str>) -> bool {
        if !matches!(page, "settings" | "screenshots") || !ui::steam(&self.prefs.theme) {
            return false;
        }
        let arg = match page {
            "settings" if self.steam.settings.show(arg) => Some("account"),
            "screenshots" => {
                self.steam.screenshots.show();
                arg
            }
            _ => arg,
        };
        self.registry.navigate(page, arg);
        true
    }

    pub fn navigate(&mut self, page: String, arg: Option<String>) {
        if !crate::parental::may_go(self, &page, arg.as_deref()) {
            return;
        }
        if self.own_window(&page, arg.as_deref()) {
            return;
        }
        match crate::links::instead(&page, arg.as_deref()) {
            Some(url) => self.open_page(crate::steam::web_page::PAGE.into(), Some(url)),
            None => self.open_page(page, arg),
        }
    }

    /// Like [`Self::navigate`], but Aurora's own page also for people who have chosen Steam's.
    pub(crate) fn open_page(&mut self, page: String, arg: Option<String>) {
        if page != self.prefs.page || arg != self.current_arg {
            self.back.push((self.prefs.page.clone(), self.current_arg.clone()));
            self.forward.clear();
        }
        self.go(page, arg);
    }

    fn go(&mut self, page: String, arg: Option<String>) {
        self.overlay.desktop_navigation_changed();
        self.registry.navigate(&page, arg.as_deref());
        self.prefs.page = page;
        self.current_arg = arg;
    }

    /// The pages that were visited belong to the account that has gone: its own
    /// profile stands among them with its number or its name.
    fn forget_way(&mut self) {
        self.back.clear();
        self.forward.clear();
        self.steam.shell.forget_account();
        if self.prefs.page == crate::steam::web_page::PAGE {
            self.current_arg = None;
            crate::steam::web_page::forget_account(self);
        }
    }

    pub(crate) fn restore_desktop_page(&mut self) {
        self.registry.navigate(&self.prefs.page, self.current_arg.as_deref());
    }

    pub fn go_back(&mut self) {
        self.turn(true);
    }

    pub fn go_forward(&mut self) {
        self.turn(false);
    }

    /// One step along the pages that were visited. In front of a closed one the question
    /// comes up, and nothing moves.
    fn turn(&mut self, back: bool) {
        let from = if back { &self.back } else { &self.forward };
        let Some((page, arg)) = from.last().cloned() else { return };
        if !crate::parental::may_go(self, &page, arg.as_deref()) {
            return;
        }
        let (from, to) = if back { (&mut self.back, &mut self.forward) } else { (&mut self.forward, &mut self.back) };
        from.pop();
        to.push((self.prefs.page.clone(), self.current_arg.clone()));
        self.return_to(page, arg);
        crate::steam::web_page::turned(self, back);
    }

    /// Show a page again, without what its link did: ask a friend to be watched, say.
    fn return_to(&mut self, page: String, arg: Option<String>) {
        let arg = crate::links::retained_page_arg(&page, arg.as_deref()).map(String::from);
        self.go(page, arg);
    }

    pub fn apply_actions(&mut self, ctx: &egui::Context, mut actions: Vec<Action>) {
        let now = ctx.input(|i| i.time);
        let pages = crate::links::take_pages();
        // Another window has asked for the page, or the tray.
        if !pages.is_empty() && (self.hidden || ctx.input_for(egui::ViewportId::ROOT, |i| i.viewport().focused == Some(false))) {
            self.steam.settings.to_main = true;
            ctx.request_repaint_of(egui::ViewportId::ROOT);
        }
        actions.extend(pages);
        for a in actions {
            match a {
                Action::Navigate { page, arg } if !crate::parental::may_go(self, &page, arg.as_deref()) => {}
                Action::OpenChat(_) | Action::OpenGroupChat { .. } | Action::JoinGroupInvite { .. }
                    if !crate::parental::may(self, Some(model::parental::Feature::Friends), Some(crate::parental::Then::Go(a.clone()))) => {}
                Action::Navigate { page, arg } => {
                    if !self.bigpicture.active && self.own_window(&page, arg.as_deref()) {
                        continue;
                    }
                    if self.prefs.small_mode && !self.bigpicture.active {
                        self.prefs.small_mode = false;
                    }
                    if !self.bigpicture.navigate(ctx, &page, arg.as_deref()) {
                        self.navigate(page, arg);
                    }
                }
                Action::Toast(text) => {
                    // Queueing many games at once says so once.
                    self.toasts.retain(|t| t.title != text || !t.body.is_empty());
                    self.toast(now, text, "");
                }
                Action::SetTheme(t) => self.prefs.theme = t,
                Action::SetZoom(z) => self.prefs.zoom = z.clamp(0.7, 2.0),
                Action::SetEnabled { id, enabled } => {
                    self.registry.set_enabled(&id, enabled);
                    self.prefs.disabled.retain(|d| d != &id);
                    if !enabled {
                        self.prefs.disabled.push(id);
                    }
                }
                Action::OpenChat(id) if crate::steam::chat::open(self, ctx, ChatTarget::Friend(id)) => {}
                Action::OpenChat(id) => self.navigate("community".into(), Some(id.to_string())),
                Action::OpenGroupChat { group_id, chat_id } if crate::steam::chat::open(self, ctx, ChatTarget::Group(group_id)) => {
                    crate::steam::chat::choose_channel(self, group_id, chat_id);
                }
                Action::OpenGroupChat { group_id, chat_id } => {
                    let arg = match chat_id {
                        Some(cid) => format!("group:{group_id}:{cid}"),
                        None => format!("group:{group_id}"),
                    };
                    if self.friends_window.open {
                        self.friends_window.chat = Some(crate::builtin::group_chat::ChatTarget::Group(group_id));
                        self.friends_window.group_ui.chat_id = chat_id;
                    }
                    self.navigate("community".into(), Some(arg));
                }
                Action::ReloadLocal => {
                    if let Ok(l) = local::load(Some(self.local.steam_root.clone())) {
                        self.set_local(l);
                        crate::builtin::tools::changed(ctx);
                    }
                }
                Action::MarkRead(id) => {
                    self.state.unread.remove(&id);
                }
                Action::MarkGroupRead { group_id, chat_id } => {
                    if let Some(ts) = self.state.mark_group_read(group_id, chat_id) {
                        self.client.send(Command::AckGroupMessage { group_id, chat_id, timestamp: ts });
                    }
                }
                Action::JoinGroupInvite { group_id, chat_id, code } => {
                    self.client.send(Command::JoinChatGroup { group_id, chat_id, invite_code: code });
                }
                Action::ToggleOverlay => self.overlay.toggle(),
                Action::ToggleSmallMode => self.prefs.small_mode = !self.prefs.small_mode,
                Action::EnterBigPicture => self.bigpicture.enter(ctx),
                Action::JoinGame { app_id, friend, connect } => {
                    let now = ctx.input(|i| i.time);
                    if let Err(msg) = client::safe_connect_args(&connect) {
                        self.toast(now, i18n::t!("Something went wrong"), msg);
                    } else if self.overlay.game.is_some_and(|(id, _)| id == app_id) && !connect.trim().is_empty() && self.state.hears_joins(app_id) {
                        self.client.send(Command::JoinRunningGame { app_id, friend, connect });
                    } else if self.overlay.game.is_some_and(|(id, _)| id == app_id) {
                        // A second copy would just fight the first one.
                        self.toast(now, i18n::tr("The game is already running"), i18n::tr("Join from the game's own menu."));
                    } else if let Some(g) = self.local.games.iter().find(|g| g.app_id == app_id) {
                        self.launch_popup = Some(crate::launch_popup::LaunchPopup::new(app_id, g.name.clone(), now));
                        self.client.send(Command::Launch { app_id, install_dir: g.install_dir.clone(), args: client::LaunchArgs::join(friend, connect) });
                    } else if self.state.hides(app_id) {
                        crate::parental::game_closed(self);
                    } else {
                        self.navigate("library".into(), Some(format!("install:{app_id}")));
                    }
                }
                Action::HandOver(errand) => {
                    let title = if errand == client::Errand::SteamLink { i18n::t!("Opening Steam Link…") } else { i18n::t!("Opening Steam…") };
                    self.toast(ctx.input(|i| i.time), title, i18n::t!("This can take a minute."));
                    self.client.send(Command::HandOver(errand));
                }
                Action::SetLanguage(code) => {
                    if let Some(lang) = i18n::Lang::from_code(&code) {
                        i18n::set_language(lang);
                        self.prefs.language = Some(code);
                    }
                }
                Action::ActivateTheme(id) => {
                    let err_msg = if let Ok(mut st) = self.themes.lock() {
                        match st.manager.activate(id.as_deref()) {
                            Ok(()) => {
                                self.prefs.active_theme_id = id.clone();
                                st.last_error = None;
                                st.revision = st.revision.wrapping_add(1);
                                st.dirty = true;
                                None
                            }
                            Err(e) => {
                                let msg = e.to_string();
                                st.last_error = Some(msg.clone());
                                st.dirty = true;
                                Some(msg)
                            }
                        }
                    } else {
                        None
                    };
                    if let Some(msg) = err_msg {
                        self.toast(now, "Theme error", msg);
                    }
                }
                Action::ReloadThemes => {
                    if let Ok(mut st) = self.themes.lock() {
                        st.manager.scan();
                        st.last_error = None;
                        st.revision = st.revision.wrapping_add(1);
                        st.dirty = true;
                    }
                }
                Action::SetThemeOption { theme_id, key, value } => {
                    let err_msg = if let Ok(mut st) = self.themes.lock() {
                        match st.manager.set_option_str(&theme_id, &key, &value) {
                            Ok(()) => {
                                st.last_error = None;
                                st.revision = st.revision.wrapping_add(1);
                                st.dirty = true;
                                None
                            }
                            Err(e) => {
                                let msg = e.to_string();
                                st.last_error = Some(msg.clone());
                                Some(msg)
                            }
                        }
                    } else {
                        None
                    };
                    if let Some(msg) = err_msg {
                        self.toast(now, "Theme option error", msg);
                    }
                }
            }
        }
        let pages = self.registry.pages();
        if !pages.iter().any(|p| p.id == self.prefs.page) {
            self.prefs.page = "library".into();
        }
    }
}

impl SteamApp {
    fn sync_client_preferences(&mut self, force: bool) {
        let revision = client::preferences_revision();
        if !force && self.preferences_revision == Some(revision) {
            return;
        }
        self.prefs.proton_override = client::proton_override();
        self.prefs.proton_per_app = client::app_protons();
        self.prefs.gameplay_downloads = client::gameplay_downloads();
        self.prefs.controller = client::controller_settings();
        self.prefs.controller_bindings = client::app_bindings();
        self.preferences_revision = Some(revision);
    }

    fn sync_theme_state(&mut self, ctx: &egui::Context) {
        let now = ctx.input(|i| i.time);
        let (active_theme, fonts_key, custom_fonts, bg_path, bg_wrap, logo_path, new_snapshot, new_lib_nodes, rev) = {
            let mut st = self.themes.lock().unwrap();
            let native = st.manager.uses_native_appearance();
            if !st.dirty && st.revision == self.synced_revision && !native && !st.hot_reload
                && !self.prefs.hot_reload_themes && self.applied_theme.as_ref() == Some(&self.prefs.theme)
                && st.manager.resolved.as_ref().is_none_or(|theme| {
                    let want_wrap = if theme.background_fit == themes::BackgroundFit::Tile {
                        egui::TextureWrapMode::Repeat
                    } else {
                        egui::TextureWrapMode::ClampToEdge
                    };
                    (theme.background_path.is_none()
                        || self.bg_tex.as_ref().is_some_and(|(_, w, _)| *w == want_wrap))
                        && (theme.logo_path.is_none() || self.logo_tex.is_some())
                })
            {
                return;
            }
            self.prefs.hot_reload_themes = st.hot_reload;
            self.prefs.active_theme_id = st.manager.active_id.clone();

            // The watcher reads desktop settings off the UI thread. Keep it
            // alive only for opted-in themes, independently of file hot reload.
            if native {
                let watcher = self.native_appearance.get_or_insert_with(themes::native::NativeAppearanceWatcher::new);
                if let Some(appearance) = watcher.latest() {
                    if st.manager.set_native_appearance(appearance) {
                        st.revision = st.revision.wrapping_add(1);
                        st.dirty = true;
                    }
                }
                if let Some(artwork) = watcher.latest_artwork() {
                    if !self.applied_native_artwork.as_ref().is_some_and(|old| Arc::ptr_eq(old, &artwork))
                        && ui::native_style::install(ctx, &artwork)
                    {
                        self.applied_native_artwork = Some(artwork);
                    }
                }
                ctx.request_repaint_after(std::time::Duration::from_millis(500));
            } else {
                self.native_appearance = None;
                self.applied_native_artwork = None;
                ui::native_style::clear(ctx);
            }

            if st.hot_reload && st.manager.active_id.is_some() && (now - self.last_hot_reload_check).abs() >= 0.5 {
                self.last_hot_reload_check = now;
                if st.manager.check_hot_reload() {
                    st.revision = st.revision.wrapping_add(1);
                    st.dirty = true;
                }
                ctx.request_repaint_after(std::time::Duration::from_millis(500));
            }

            let changed = st.dirty || st.revision != self.synced_revision;
            st.dirty = false;
            let rev = st.revision;

            if let Some(res) = st.manager.resolved.as_ref() {
                let theme = res.theme.clone();
                let wp = theme.weight_preset;
                let grey = if ui::steam(&theme) { ":grey" } else { "" };
                let fonts_key = Some(match res.custom_fonts.as_ref() {
                    Some(_) => format!("{wp:?}:{}:{rev}{grey}", res.meta.id),
                    None => format!("{wp:?}{grey}"),
                });
                let custom_fonts = if self.applied_fonts_key != fonts_key { res.custom_fonts.clone() } else { None };
                let snap = changed.then(|| Some(snapshot_resolved(res)));
                let lib_nodes = changed.then(|| res.layout.library.clone());
                let bg_wrap = if res.background_fit == themes::BackgroundFit::Tile {
                    egui::TextureWrapMode::Repeat
                } else {
                    egui::TextureWrapMode::ClampToEdge
                };
                (theme, fonts_key, custom_fonts, res.background_path.clone(), bg_wrap, res.logo_path.clone(), snap, lib_nodes, rev)
            } else {
                let theme = Theme::default();
                let fonts_key = Some(format!("{:?}", theme.weight_preset));
                let snap = changed.then_some(None);
                let lib_nodes = changed.then(Vec::new);
                (theme, fonts_key, None, None, egui::TextureWrapMode::ClampToEdge, None, snap, lib_nodes, rev)
            }
        };

        if let Some(snap) = new_snapshot {
            self.resolved_snapshot = snap;
        }
        if let Some(nodes) = new_lib_nodes {
            *self.library_layout.lock().unwrap() = nodes;
        }
        self.synced_revision = rev;
        self.prefs.theme = active_theme;

        if self.applied_theme.as_ref() != Some(&self.prefs.theme) {
            self.prefs.theme.apply(ctx);
            self.applied_theme = Some(self.prefs.theme.clone());
        }
        if self.applied_fonts_key != fonts_key {
            ui::install_fonts_for_theme(ctx, lcd_subpixel_enabled(&self.prefs.theme), self.prefs.theme.weight_preset, custom_fonts.as_ref());
            if let Some(session) = &self.overlay.ingame {
                ui::install_fonts_for_theme(&session.ctx, false, self.prefs.theme.weight_preset, custom_fonts.as_ref());
            }
            self.applied_fonts_key = fonts_key;
        }
        sync_texture(ctx, &mut self.bg_tex, bg_path.as_deref(), bg_wrap, "theme-bg");
        sync_texture(ctx, &mut self.logo_tex, logo_path.as_deref(), egui::TextureWrapMode::ClampToEdge, "theme-logo");
    }

    /// The next track, and what pauses the music. Also while the window gets no frames.
    fn tick_music(&mut self, ctx: &egui::Context) {
        let error = crate::music::player().tick(ctx, self.state.voice.call.is_some());
        if let Some(e) = error {
            self.toast(ctx.input(|i| i.time), i18n::t!("Couldn't play the music"), i18n::tr_dyn(&e));
        }
    }

    /// A game waits for an answer before it starts.
    fn launch_question(&mut self, actions: &mut Vec<Action>) -> bool {
        let env = Env {
            state: &self.state, local: &self.local, theme: &self.prefs.theme,
            zoom: self.prefs.zoom, client: &self.client, actions,
        };
        let library = self.state.phase == Phase::LoggedIn
            && self.registry.with_ext::<crate::builtin::library::Library, _>("library", env, |lib, _| lib.launch_dialog_pending()).unwrap_or(false);
        library || self.web_game.is_some() || !self.anti_cheat_notices.is_empty() || !self.tools_notices.is_empty() || !self.shared_copy_notices.is_empty() || !self.old_saves_notices.is_empty() || !self.agreements.is_empty() || !self.steam.launch_choices.is_empty()
    }

    /// Ask before a link of the web window starts a game.
    fn web_game_question(&mut self, ctx: &egui::Context) {
        use crate::builtin::tools::{Look, question};
        let Some((id, name)) = &self.web_game else { return };
        let title = i18n::t!("Start {name}?", name = name);
        let text = i18n::t!("A page of Steam's website wants to start this game.").to_string();
        let Some(answer) = question(ctx, &self.prefs.theme, "web-game", &title, &[text], &[(i18n::t!("Play"), Look::Main), (i18n::t!("Cancel"), Look::Other)]) else { return };
        if answer == 0 {
            self.pending_links.push(format!("steam://run/{id}"));
        }
        self.web_game = None;
    }

    /// Ask before a game starts whose copies the family plays already. Steam
    /// tells late who plays what, so the answer can be to start.
    fn shared_copy_question(&mut self, ctx: &egui::Context) {
        use crate::builtin::tools::{Look, question};
        use i18n::t;
        let Some(notice) = self.shared_copy_notices.front() else { return };
        let title = t!("All copies of {name} are in use", name = self.state.app_name(notice.app_id).unwrap_or_default());
        let names: Vec<String> = notice.playing.iter().map(|id| self.state.persona(*id).display_name()).collect();
        let text = [
            t!("Your Steam Family is using it: {names}", names = names.join(", ")),
            t!("If no copy is free, Steam can close the game after a few minutes. A copy may be free again without Aurora knowing it yet.").to_string(),
        ];
        let buttons = [(t!("Start anyway"), Look::Main), (t!("Cancel"), Look::Other)];
        let Some(answer) = question(ctx, &self.prefs.theme, "shared-copy", &title, &text, &buttons) else { return };
        let SharedCopyNotice { app_id, install_dir, args, .. } = self.shared_copy_notices.pop_front().unwrap();
        crate::launch_popup::answered(&mut self.launch_popup, ctx.input(|i| i.time), app_id, answer == 0);
        if answer == 0 {
            self.client.send(Command::Launch { app_id, install_dir, args: client::LaunchArgs { copies_anyway: true, ..args } });
        }
    }

    /// Ask before a game starts with new saves and settings, although those from
    /// before it was moved are still in another library.
    fn old_saves_question(&mut self, ctx: &egui::Context) {
        use crate::builtin::tools::{Look, question};
        use i18n::t;
        let Some(notice) = self.old_saves_notices.front() else { return };
        let title = t!("Bring over the saves of {name}?", name = self.state.app_name(notice.app_id).unwrap_or_default());
        let text = [
            t!("The game has no saves and settings in its present folder. Those of an earlier installation are still in {path}.", path = notice.from.display()),
            t!("If it starts without them, it begins with new ones, and the old ones stay where they are.").to_owned(),
        ];
        let buttons = [(t!("Bring them over"), Look::Main), (t!("Start without them|saves"), Look::Other), (t!("Cancel"), Look::Other)];
        let Some(answer) = question(ctx, &self.prefs.theme, "old-saves", &title, &text, &buttons) else { return };
        let OldSavesNotice { app_id, install_dir, args, from } = self.old_saves_notices.pop_front().unwrap();
        crate::launch_popup::answered(&mut self.launch_popup, ctx.input(|i| i.time), app_id, answer < 2);
        match answer {
            0 => self.client.send(Command::BringSaves { app_id, install_dir, from, args }),
            1 => self.client.send(Command::Launch { app_id, install_dir, args: client::LaunchArgs { without_saves: true, ..args } }),
            _ => {}
        }
    }

    fn anti_cheat_notice(&mut self, ctx: &egui::Context, actions: &mut Vec<extensions::Action>) {
        use i18n::t;
        use ui::{icons, widgets as w};

        let Some(notice) = self.anti_cheat_notices.front() else { return };
        let app_id = notice.app_id;
        let name = self.state.app_name(app_id).unwrap_or_default();
        let theme = &self.prefs.theme;
        let mut play = false;
        let mut use_official = false;
        let mut cancel = false;
        let modal = w::modal(ctx, egui::Id::unique(("anti-cheat-launch", app_id))).show(ctx, |ui| {
            ui.set_width(500.0);
            ui.label(w::text(icons::WARNING, 28.0, theme.danger));
            ui.label(w::text_bold(t!("Play anti-cheat games at your own risk"), 20.0, theme.text));
            ui.add_space(6.0);
            for text in [
                t!("{name} uses anti-cheat. Aurora will start it through the windowless Steam host.", name = name).to_string(),
                t!("The anti-cheat may see this as an unsupported setup. That can mean a kick, a game ban or a Steam (VAC) ban on your account, and bans are usually permanent.").to_string(),
                t!("Some games won't start, or can't go online, without the official client.").to_string(),
            ] {
                ui.add(egui::Label::new(w::text(text, 14.0, theme.text_dim)).wrap());
                ui.add_space(6.0);
            }
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                let button = w::button(ui, theme, None, t!("Cancel"), w::Kind::Secondary, w::Size::Md);
                w::autofocus(&button, true);
                cancel = button.clicked();
                use_official = w::button(ui, theme, Some(icons::PLAY), t!("Start through official Steam"), w::Kind::Primary, w::Size::Md).clicked();
                play = w::button(ui, theme, Some(icons::PLAY), t!("Continue"), w::Kind::Danger, w::Size::Md).clicked();
            });
        });
        if !play && !use_official && !cancel && !modal.should_close() {
            return;
        }
        let notice = self.anti_cheat_notices.pop_front().unwrap();
        let launching = play || use_official;
        crate::launch_popup::answered(&mut self.launch_popup, ctx.input(|i| i.time), app_id, launching);
        if use_official {
            let env = extensions::Env {
                state: &self.state,
                local: &self.local,
                theme: &self.prefs.theme,
                zoom: self.prefs.zoom,
                client: &self.client,
                actions,
            };
            if self
                .registry
                .with_ext::<crate::builtin::library::Library, _>("library", env, |lib, _| {
                    lib.set_game_launch_route(app_id, client::LaunchRoute::OfficialSteam);
                })
                .is_none()
            {
                client::set_app_launch_route(app_id, client::LaunchRoute::OfficialSteam);
            }
            let AntiCheatNotice { app_id, install_dir, args, skip_cloud } = notice;
            self.client.send(if skip_cloud {
                Command::LaunchWithoutCloud { app_id, install_dir, args }
            } else {
                Command::Launch { app_id, install_dir, args }
            });
        } else if play {
            self.prefs.anti_cheat_acknowledged.insert(app_id);
            client::acknowledge_anti_cheat(app_id);
            let AntiCheatNotice { app_id, install_dir, args, skip_cloud } = notice;
            self.client.send(if skip_cloud {
                Command::LaunchWithoutCloud { app_id, install_dir, args }
            } else {
                Command::Launch { app_id, install_dir, args }
            });
        }
    }

    fn show_window(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame, token: Option<String>) {
        self.tray.activate_window(frame, token);
        self.hidden = false;
        ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
        if !self.tray.wayland() {
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
        }
        ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
    }

    /// After `--tray`: show the window after all if the sign-in needs the
    /// player, or if no tray appears that could bring the window back.
    fn settle_in_tray(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        let Some(until) = self.tray_start else { return };
        let now = std::time::Instant::now();
        let signed_in = self.state.phase == Phase::LoggedIn;
        let asks = !signed_in && (self.login.signing_in.is_none() || matches!(self.state.phase, Phase::Guard(_)));
        let tray = self.tray.available();
        if self.hidden && (asks || (!tray && now >= until)) {
            self.show_window(ctx, frame, None);
        }
        if !self.hidden || (signed_in && tray) {
            self.tray_start = None;
        } else if !tray {
            ctx.request_repaint_after_for(until.saturating_duration_since(now), egui::ViewportId::ROOT);
        }
    }

    /// Hide the main window while a tray host can bring it back.
    fn hide_to_tray(&mut self, ctx: &egui::Context) {
        ctx.forget_all_images();
        self.pending_memory_trim = 1;
        if self.tray.available() {
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
            self.hidden = true;
        } else {
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
        }
    }


    fn handle_links(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame, actions: &mut Vec<Action>) {
        while let Ok(request) = self.links.try_recv() {
            if !wants_window(&request, &mut self.exit_wait) {
                continue;
            }
            let in_game = self.state.phase == Phase::LoggedIn
                && crate::links::is_aurora_link(&request.arg)
                && (self.overlay.is_visible() || self.overlay.game_has_focus(&self.local));
            if in_game {
                self.overlay.open_for_game_request(ctx);
                self.pending_links.push(request.arg);
            } else {
                self.show_window(ctx, frame, request.activation_token);
                if request.arg != "show" {
                    self.pending_links.push(request.arg);
                }
            }
        }
        // Allow Big Picture / Steam Deck launch requests even while on the login screen.
        let mut remaining = Vec::new();
        for raw in std::mem::take(&mut self.pending_links) {
            if let Some((deck_preview, windowed)) = crate::links::big_picture_mode(&raw) {
                self.bigpicture.enter_requested(ctx, deck_preview, windowed);
            } else {
                remaining.push(raw);
            }
        }
        self.pending_links = remaining;
        if self.state.phase != Phase::LoggedIn {
            return;
        }
        let mut routed = Vec::new();
        for raw in std::mem::take(&mut self.pending_links) {
            self.route_link(ctx, &raw, &mut routed);
        }
        if routed.is_empty() {
            return;
        }
        if self.overlay.is_visible() || self.overlay.game_has_focus(&self.local) {
            self.route_overlay_actions(routed, actions);
        } else {
            actions.extend(routed);
        }
    }

    fn handle_game_overlay(&mut self, ctx: &egui::Context, app_id: model::AppId, dialog: &str, target: &str, actions: &mut Vec<Action>) {
        use crate::builtin::hub::{HubTab, View};
        let accepts = self.overlay.accepts_game_request(app_id);
        if dialog == "url" {
            if accepts && crate::links::is_aurora_link(target) {
                self.overlay.open_for_game_request(ctx);
                let mut routed = Vec::new();
                self.route_link(ctx, target, &mut routed);
                self.route_overlay_actions(routed, actions);
            } else {
                crate::links::open_http(target);
            }
            return;
        }
        if !accepts {
            // No overlay to show a player in: their page on the web.
            if let Some(url) = dialog.strip_prefix("user:").and_then(|_| crate::links::profile_url(target)) {
                crate::links::open_http(&url);
            }
            return;
        }
        let (page, arg) = match dialog {
            "friends" | "players" | "invite" | "invite_connect" => ("community".into(), None),
            "settings" => ("settings".into(), None),
            "community" | "officialgamegroup" => View::Hub { app: app_id, tab: HubTab::All }.to_page(),
            "stats" | "achievements" => View::Achievements { app: app_id, friend: None }.to_page(),
            "user:chat" => {
                let Ok(id) = target.parse::<u64>() else { return };
                ("community".into(), Some(id.to_string()))
            }
            name if name.starts_with("user:") => {
                let Ok(id) = target.parse::<u64>() else { return };
                ("profile".into(), Some(id.to_string()))
            }
            _ => return,
        };
        self.overlay.open_for_game_request(ctx);
        self.overlay.show_page(page, arg);
    }

    pub(crate) fn route_link(&mut self, ctx: &egui::Context, raw: &str, actions: &mut Vec<Action>) -> bool {
        use crate::links::Link;
        let nav = |page: &str, arg: Option<String>| Action::Navigate { page: page.into(), arg };
        if let Some((deck_preview, windowed)) = crate::links::big_picture_mode(raw) {
            self.bigpicture.enter_requested(ctx, deck_preview, windowed);
            return true;
        }
        if let Some((page, arg)) = crate::links::in_app(raw) {
            actions.push(Action::Navigate { page, arg });
            return true;
        }
        match crate::links::parse(raw) {
            Some(Link::Run(id)) => match self.local.games.iter().find(|g| g.app_id == id) {
                // A soundtrack: the library plays it, and nothing starts.
                Some(_) if self.state.apps.as_ref().and_then(|a| a.get(&id)).is_some_and(|a| a.kind == "music") => {
                    let env = Env {
                        state: &self.state, local: &self.local, theme: &self.prefs.theme,
                        zoom: self.prefs.zoom, client: &self.client, actions,
                    };
                    self.registry.with_ext::<crate::builtin::library::Library, _>("library", env, |lib, cx| lib.run_main_action(cx, id));
                }
                Some(g) => {
                    let now = ctx.input(|i| i.time);
                    self.launch_popup = Some(crate::launch_popup::LaunchPopup::new(id, g.name.clone(), now));
                    // Shortcuts use these links: same launch options as the Play button.
                    let env = Env {
                        state: &self.state, local: &self.local, theme: &self.prefs.theme,
                        zoom: self.prefs.zoom, client: &self.client, actions,
                    };
                    let args = self.registry.with_ext::<crate::builtin::library::Library, _>("library", env, |lib, _| lib.launch_args_for(id)).unwrap_or_default();
                    self.client.send(Command::Launch { app_id: id, install_dir: g.install_dir.clone(), args });
                }
                None if self.state.hides(id) => crate::parental::game_closed(self),
                None => actions.push(nav("library", Some(format!("install:{id}")))),
            },
            Some(Link::Install(id)) => actions.push(nav("library", Some(format!("install:{id}")))),
            Some(Link::Uninstall(id)) => actions.push(nav("library", Some(format!("uninstall:{id}")))),
            Some(Link::Validate(id)) => actions.push(nav("library", Some(format!("ask-verify:{id}")))),
            Some(Link::CdKeys(id)) if ui::steam(&self.prefs.theme) => actions.push(nav("library", Some(format!("cdkeys:{id}")))),
            Some(Link::Store(id)) => actions.push(nav("store", Some(format!("app:{id}")))),
            Some(Link::Recording(id)) => actions.push(nav("screenshots", Some(format!("{id}/recording")))),
            Some(Link::Connect { addr, password }) => {
                let target = match password {
                    Some(pw) => format!("connect:{addr}|{pw}"),
                    None => format!("connect:{addr}"),
                };
                actions.push(nav("servers", Some(target)));
            }
            Some(Link::Watch(id)) => actions.push(nav(crate::builtin::community_home::PAGE, Some(format!("watch:{id}")))),
            Some(Link::Page(p)) => actions.push(nav(p, None)),
            // Over a game the page opens in the overlay.
            Some(Link::Friends) if ui::steam(&self.prefs.theme) && !self.bigpicture.active && !self.overlay.is_visible() => crate::steam::friends::open(self),
            Some(Link::Friends) => actions.push(nav("community", None)),
            Some(Link::Web(url)) => _ = crate::links::open_http(&url),
            Some(Link::Show) => {}
            Some(Link::Unsupported | Link::CdKeys(_)) => {
                let link: String = raw.chars().take(100).collect();
                self.toast(ctx.input(|i| i.time), i18n::t!("This Steam link isn't supported."), link);
            }
            None => return false,
        }
        true
    }

    pub(crate) fn route_overlay_actions(&mut self, routed: Vec<Action>, other: &mut Vec<Action>) {
        for action in routed {
            match action {
                Action::Navigate { page, arg } => self.overlay.show_page(page, arg),
                Action::OpenChat(id) => crate::overlay::open_chat(self, id, other),
                Action::OpenGroupChat { group_id, chat_id } => crate::overlay::open_group_channel(self, group_id, chat_id),
                action => other.push(action),
            }
        }
    }

    fn handle_tray(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame, actions: &mut Vec<Action>) {
        for event in self.tray.poll(ctx) {
            match event.command {
                TrayCmd::Show => self.show_window(ctx, frame, event.activation_token),
                TrayCmd::Menu(..) => {}
                TrayCmd::Page(page) => {
                    self.show_window(ctx, frame, event.activation_token);
                    actions.push(Action::Navigate { page: page.into(), arg: None });
                }
                TrayCmd::Friends => crate::steam::friends::open(self),
                TrayCmd::Chat(target) if crate::steam::chat::open(self, ctx, target) => {}
                TrayCmd::Chat(_) if !crate::parental::may(self, Some(model::parental::Feature::Friends), None) => {}
                TrayCmd::Chat(target) => {
                    self.friends_window.open = true;
                    self.friends_window.chat = Some(target);
                    self.friends_window.group_ui.chat_id = None;
                }
                TrayCmd::Status(s) => self.client.send(Command::SetPersonaState(s)),
                TrayCmd::Play(id) => {
                    use crate::builtin::library::{Library, MainAction};
                    self.exit_wait = None;
                    let env = Env {
                        state: &self.state, local: &self.local, theme: &self.prefs.theme,
                        zoom: self.prefs.zoom, client: &self.client, actions,
                    };
                    let ready = self.registry.with_ext::<Library, _>("library", env, |lib, cx| {
                        let ready = lib.main_action(cx, id) == MainAction::Play;
                        if ready {
                            lib.run_main_action(cx, id);
                        }
                        ready
                    });
                    if ready == Some(true) {
                        self.tray_game = true;
                        let name = self.local.games.iter().find(|g| g.app_id == id).map(|g| g.name.clone()).unwrap_or_default();
                        self.launch_popup = Some(crate::launch_popup::LaunchPopup::new(id, name, ctx.input(|i| i.time)));
                    } else {
                        // Running, updating…: its page says so, and what to do.
                        self.show_window(ctx, frame, event.activation_token);
                        actions.push(Action::Navigate { page: "library".into(), arg: Some(id.to_string()) });
                    }
                }
                TrayCmd::Exit => {
                    self.request_exit(ctx);
                    // There is a question, or something to wait for.
                    if !self.exiting {
                        self.show_window(ctx, frame, event.activation_token);
                    }
                }
            }
        }
    }
}

impl SteamApp {
    /// A download is running, paused or queued.
    pub(crate) fn shared_flags(&self) -> crate::builtin::settings::SharedFlags {
        self.flags.clone()
    }

    pub fn has_touchscreen(&self) -> bool {
        self.bigpicture.system.has_touchscreen()
    }

    pub fn downloading(&self) -> bool {
        !self.state.download_queue.is_empty() || self.state.downloads.values().any(|d| !matches!(d.phase, model::DownloadPhase::Done | model::DownloadPhase::Failed))
    }

    /// Exit the app, asking first if a download is in progress (like Steam) or
    /// a game runs whose saves Aurora sends.
    pub fn request_exit(&mut self, ctx: &egui::Context) {
        if self.exit_wait.is_some() {
            return;
        }
        if self.exit_asks(ctx) {
            self.confirm_exit = true;
        } else {
            self.answer_exit(ctx, ExitAnswer::Exit);
        }
    }

    /// Whether there is something to ask before exiting. Until it is known which
    /// games run, which takes a moment, it is all whose saves are to be sent.
    pub(crate) fn exit_asks(&mut self, ctx: &egui::Context) -> bool {
        self.exit_games = self.look_at_games(ctx);
        self.exit_reasons_left()
    }

    fn exit_reasons_left(&self) -> bool {
        self.downloading() || still_run(&self.exit_games, &self.state).next().is_some()
    }

    /// Find out which of the games run whose saves Aurora sends once they have
    /// closed. That reads `/proc` for about a tenth of a second for each, so it
    /// happens on a thread; [`Self::games_looked_at`] takes the answer. Returns the games.
    fn look_at_games(&mut self, ctx: &egui::Context) -> Vec<model::AppId> {
        let me = self.state.steam_id;
        let games: Vec<_> = client::offline::cloud_open(me).into_iter().map(|g| g.0).collect();
        self.exit_looked = std::time::Instant::now();
        self.exit_look = (!games.is_empty()).then(|| {
            let ((tx, rx), ctx) = (mpsc::channel(), ctx.clone());
            std::thread::spawn(move || {
                let _ = tx.send(client::offline::which_run(me));
                ctx.request_repaint_of(egui::ViewportId::ROOT);
            });
            rx
        });
        games
    }

    fn look_again(&mut self, ctx: &egui::Context) {
        if self.exit_look.is_none() && self.exit_looked.elapsed() >= ExitWait::LOOK {
            self.look_at_games(ctx);
        }
    }

    /// Take the answer of [`Self::look_at_games`], if it is there.
    fn games_looked_at(&mut self) {
        let games = match self.exit_look.as_ref().map(|look| look.try_recv()) {
            Some(Ok(games)) => games,
            Some(Err(mpsc::TryRecvError::Empty)) => return,
            // Nothing to look at.
            Some(Err(mpsc::TryRecvError::Disconnected)) | None => Vec::new(),
        };
        if self.exit_look.take().is_some() {
            self.exit_games = games.iter().filter(|g| g.1).map(|g| g.0).collect();
        }
        let Some(wait) = &mut self.exit_wait else { return };
        let first = wait.closed.is_none();
        if let Some(app_id) = wait.know(&games, self.state.playing) {
            self.client.send(Command::StopGame { app_id });
        }
        if first && games.iter().any(|g| !g.1) {
            self.client.send(Command::LookAtLeftGames);
        }
    }

    /// Whether the question before exiting still has a reason. The download can
    /// end and the games can close while it is open.
    pub(crate) fn exit_still_asks(&mut self, ctx: &egui::Context) -> bool {
        if !self.exit_games.is_empty() {
            // Nothing tells of a game that an earlier Aurora has started.
            ctx.request_repaint_after(ExitWait::LOOK);
            self.look_again(ctx);
        }
        self.exit_reasons_left()
    }

    /// What the question before exiting says, one text for each reason to ask.
    pub(crate) fn exit_reasons(&self) -> Vec<String> {
        let download = self.downloading().then(|| i18n::t!("{game} is still downloading. If you exit, it continues the next time you open Aurora.", game = self.downloading_name()));
        let games: Vec<_> = still_run(&self.exit_games, &self.state).map(|id| self.state.app_name(id).map_or_else(|| id.to_string(), String::from)).collect();
        let games = match &games[..] {
            [] => None,
            [name] => Some(i18n::t!("{game} is still running. If you exit now, its saves won't be sent to Steam Cloud when it closes. They are sent the next time you open Aurora.", game = name)),
            _ => Some(i18n::t!("These games are still running: {games}. If you exit now, their saves won't be sent to Steam Cloud when they close. They are sent the next time you open Aurora.", games = games.join(", "))),
        };
        download.into_iter().chain(games).collect()
    }

    /// It isn't known yet whether there is anything to wait for.
    pub(crate) fn exit_wait_hidden(&self, wait: &ExitWait) -> bool {
        wait.closed.is_none() && self.state.cloud_sending.is_empty()
    }

    /// What the exit waits for.
    pub(crate) fn exit_waits_for(&self, wait: &ExitWait) -> String {
        let games: std::collections::BTreeSet<_> = self.state.cloud_sending.iter().chain(wait.closed.iter().flatten()).filter_map(|id| self.state.app_name(*id)).collect();
        let games = games.into_iter().collect::<Vec<_>>().join(", ");
        if wait.power.is_some() {
            return i18n::t!("The saves of {game} go to Steam Cloud first. If you don't wait for them, they are sent later.", game = games);
        }
        i18n::t!("Aurora exits once the saves of {game} are in Steam Cloud. If you exit now, they are sent the next time you open Aurora.", game = games)
    }

    /// Exit once the saves that are on their way have arrived.
    fn finish_exit(&mut self, ctx: &egui::Context) {
        self.games_looked_at();
        let Some(wait) = &self.exit_wait else { return };
        let closed = wait.closed.as_deref().unwrap_or_default();
        let open: Vec<_> = if closed.is_empty() { Vec::new() } else { client::offline::cloud_open(self.state.steam_id).into_iter().map(|g| g.0).filter(|id| closed.contains(id)).collect() };
        if !wait.over(&self.state, &open, std::time::Instant::now()) {
            ctx.request_repaint_after_for(std::time::Duration::from_millis(250), egui::ViewportId::ROOT);
            if !open.is_empty() {
                self.look_again(ctx);
            }
            return;
        }
        if !self.state.cloud_sending.is_empty() || !open.is_empty() {
            tracing::warn!("saves are still on their way to Steam Cloud after {} s; they go up after the next sign-in", ExitWait::LIMIT.as_secs());
        }
        // A start since the last frame got its answer and ended, so it counts on this copy.
        let late: Vec<_> = self.links.try_iter().filter(|request| wants_window(request, &mut self.exit_wait)).map(|request| request.arg).collect();
        if self.exit_wait.is_none() {
            self.pending_links.extend(late.into_iter().filter(|arg| arg != "show"));
            self.steam.settings.to_main = true;
            ctx.request_repaint_of(egui::ViewportId::ROOT);
            return;
        }
        self.end_wait(ctx);
    }

    /// Go on with what waited for the saves.
    pub(crate) fn end_wait(&mut self, ctx: &egui::Context) {
        let wait = self.exit_wait.take();
        if wait.as_ref().is_some_and(|wait| wait.update) && !crate::updater::install() {
            return;
        }
        match wait.and_then(|wait| wait.power) {
            // The demo leaves the computer alone.
            Some(_) if self.demo => {}
            Some(what) => {
                self.power = Some((what, None));
                ctx.request_repaint_of(egui::ViewportId::ROOT);
            }
            None => self.quit(ctx),
        }
    }

    /// Have the computer do what it is to do, and take the system's answer.
    fn finish_power(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        let Some((what, answer)) = self.power.take() else { return };
        let Some(answer) = answer else {
            // Save first: the session can end before Aurora has exited.
            if let Some(storage) = frame.storage_mut() {
                eframe::App::save(self, storage);
                storage.flush();
            }
            self.power = Some((what, Some(crate::power::run(what, ctx))));
            return;
        };
        match answer.try_recv() {
            Ok(Ok(())) if what != Power::Suspend => self.quit(ctx),
            Ok(Ok(())) | Err(mpsc::TryRecvError::Disconnected) => {}
            Ok(Err(why)) => self.toast(ctx.input(|i| i.time), what.label(), i18n::t!("The system refused: {why}", why = why)),
            Err(mpsc::TryRecvError::Empty) => self.power = Some((what, Some(answer))),
        }
    }

    /// Exit without a question and without a wait.
    pub(crate) fn quit(&mut self, ctx: &egui::Context) {
        self.exit_wait = None;
        self.exiting = true;
        // An Aurora that starts from here on waits for this one to end.
        self.links = mpsc::channel().1;
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }

    fn exit_dialog(&mut self, ctx: &egui::Context) {
        if self.confirm_exit && !self.exit_still_asks(ctx) {
            self.answer_exit(ctx, ExitAnswer::Exit);
        }
        if ui::steam(&self.prefs.theme) && crate::steam::launch::exit_dialog(self, ctx) {
            return;
        }
        let t = self.prefs.theme.clone();
        let couch = self.bigpicture.active;
        if let Some(wait) = self.exit_wait.clone() {
            if self.exit_wait_hidden(&wait) {
                return;
            }
            let (mut exit, mut cancel) = (false, false);
            let modal = ui::widgets::modal(ctx, egui::Id::unique("exit-wait")).show(ctx, |ui| {
                ui.set_width(500.0);
                ui.horizontal(|ui| {
                    ui.add(egui::Spinner::new().color(t.accent));
                    ui.label(ui::widgets::text_bold(i18n::t!("Finishing Steam Cloud sync…"), 19.0, t.text));
                });
                ui.add_space(10.0);
                ui.add(egui::Label::new(ui::widgets::text(self.exit_waits_for(&wait), 14.0, t.text_dim)).wrap());
                ui.add_space(26.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    exit = ui::widgets::button(ui, &t, Some(ui::icons::POWER), wait.skip(), ui::widgets::Kind::Danger, ui::widgets::Size::Md).clicked();
                    let button = ui::widgets::button(ui, &t, None, i18n::t!("Cancel"), ui::widgets::Kind::Ghost, ui::widgets::Size::Md);
                    ui::widgets::autofocus(&button, couch);
                    cancel = button.clicked();
                });
            });
            if exit {
                self.end_wait(ctx);
            } else if cancel || modal.should_close() {
                self.exit_wait = None;
            }
            return;
        }
        if !self.confirm_exit {
            return;
        }
        let reasons = self.exit_reasons();
        let (mut exit, mut tray, mut cancel) = (false, false, false);
        ui::widgets::modal(ctx, egui::Id::unique("confirm-exit")).show(ctx, |ui| {
            ui.set_width(500.0);
            ui.label(ui::widgets::text_bold(self.exit_title(), 19.0, t.text));
            for text in &reasons {
                ui.add_space(10.0);
                ui.add(egui::Label::new(ui::widgets::text(text, 14.0, t.text_dim)).wrap());
            }
            ui.add_space(26.0);
            // No tray icon: the window minimizes instead.
            let keep = match (self.downloading(), self.tray.available()) {
                (true, true) => i18n::t!("Keep downloading in the tray"),
                (true, false) => i18n::t!("Minimize and keep downloading"),
                (false, true) => i18n::t!("Continue in the tray"),
                (false, false) => i18n::t!("Minimize and continue"),
            };
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                exit = ui::widgets::button(ui, &t, Some(ui::icons::POWER), i18n::tr("Exit anyway"), ui::widgets::Kind::Danger, ui::widgets::Size::Md).clicked();
                tray = ui::widgets::button(ui, &t, None, keep, ui::widgets::Kind::Secondary, ui::widgets::Size::Md).clicked();
                cancel = ui::widgets::button(ui, &t, None, i18n::tr("Cancel"), ui::widgets::Kind::Ghost, ui::widgets::Size::Md).clicked();
            });
        });
        if exit {
            self.answer_exit(ctx, ExitAnswer::Exit);
        } else if tray {
            self.answer_exit(ctx, ExitAnswer::Tray);
        } else if cancel {
            self.answer_exit(ctx, ExitAnswer::Stay);
        }
    }

    /// The title of the question before exiting.
    pub(crate) fn exit_title(&self) -> &'static str {
        if self.downloading() { i18n::t!("A download is in progress") } else { i18n::t!("Exit Aurora") }
    }

    /// The game that downloads, for the question before exiting.
    fn downloading_name(&self) -> String {
        self.state
            .downloads
            .values()
            .find(|d| !matches!(d.phase, model::DownloadPhase::Done | model::DownloadPhase::Failed))
            .map(|d| d.app_id)
            .or_else(|| self.state.download_queue.first().copied())
            .and_then(|id| self.state.app_name(id).map(String::from))
            .unwrap_or_default()
    }

    /// The question before exiting is answered.
    pub(crate) fn answer_exit(&mut self, ctx: &egui::Context, answer: ExitAnswer) {
        self.confirm_exit = false;
        match answer {
            ExitAnswer::Exit => self.after_saves(ctx, None),
            ExitAnswer::Tray => self.hide_to_tray(ctx),
            ExitAnswer::Stay => {}
        }
    }

    /// Exit and install the update of Aurora that is ready, once the saves that
    /// are on their way have arrived.
    pub(crate) fn update_after_saves(&mut self, ctx: &egui::Context) {
        self.wait_for_saves(ctx, None, true);
    }

    /// Exit, or have the computer do `power`, once the saves that are on their
    /// way have arrived.
    pub(crate) fn after_saves(&mut self, ctx: &egui::Context, power: Option<Power>) {
        self.wait_for_saves(ctx, power, false);
    }

    fn wait_for_saves(&mut self, ctx: &egui::Context, power: Option<Power>, update: bool) {
        // A start that still waits for Steam Cloud would leave a game behind.
        if let Some(app_id) = self.state.launching.filter(|id| power != Some(Power::Suspend) && self.state.cloud_syncing.contains(id)) {
            self.client.send(Command::StopGame { app_id });
        }
        self.look_at_games(ctx);
        self.exit_wait = Some(ExitWait { since: std::time::Instant::now(), power, update, closed: None });
        self.finish_exit(ctx);
    }
}

fn finish_memory_trim(ctx: &egui::Context, pending: &mut u8) -> bool {
    if crate::chrome::take_memory_trim_request(ctx) {
        *pending = 1;
    }
    if *pending == 0 {
        return false;
    }
    *pending -= 1;
    *pending == 0
}

/// Smooth scrolling off: egui glides any wheel step of 8 points or more over
/// a few frames, and applies smaller ones at once. So each mouse-wheel step
/// becomes small point steps, all on the same frame: the page moves the
/// whole step immediately. Zoom (Ctrl/Cmd + wheel) and trackpads are left alone.
fn instant_wheel(raw_input: &mut egui::RawInput, line_points: f32) {
    use egui::{Event, MouseWheelUnit, TouchPhase};
    const STEP: f32 = 7.5;
    let events = std::mem::take(&mut raw_input.events);
    for event in events {
        match event {
            Event::MouseWheel { unit: unit @ (MouseWheelUnit::Line | MouseWheelUnit::Point), delta, phase: TouchPhase::Move, source, modifiers } if !modifiers.command && source != egui::MouseWheelSource::Trackpad => {
                let points = if unit == MouseWheelUnit::Line { delta * line_points } else { delta };
                let n = (points.length() / STEP).ceil().max(1.0) as usize;
                for _ in 0..n.min(400) {
                    raw_input.events.push(Event::MouseWheel { unit: MouseWheelUnit::Point, delta: points / n as f32, phase: TouchPhase::Move, source, modifiers });
                }
            }
            other => raw_input.events.push(other),
        }
    }
}

/// How much farther than the desktop says the wheel goes, unless the settings say otherwise.
pub(crate) const SCROLL_SPEED: f32 = 2.0;

/// The scroll settings, and scrolling with the middle button, for the input of one window.
pub(crate) fn scroll_input(ctx: &egui::Context, raw_input: &mut egui::RawInput, autoscroll: Option<&mut crate::autoscroll::AutoScroll>, speed: f32, smooth: bool) {
    if (speed - 1.0).abs() >= f32::EPSILON {
        for event in &mut raw_input.events {
            if let egui::Event::MouseWheel { delta, modifiers, .. } = event
                && !modifiers.command
            {
                *delta *= speed;
            }
        }
    }
    // After the speed setting: autoscroll's speed follows the pointer.
    if let Some(autoscroll) = autoscroll {
        autoscroll.feed(raw_input);
    }
    if !smooth {
        instant_wheel(raw_input, ctx.options(|o| o.input_options.line_scroll_speed));
    }
}

impl eframe::App for SteamApp {
    /// Runs before every frame, and also while the window gets no frames
    /// (minimized or behind a fullscreen game on Wayland). This drives the
    /// in-game overlay and handles the window overlay's shortcut.
    fn logic(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        crate::voice_keys::look_at_focus(ctx);
        crate::builtin::profile::backdrop::drop_hidden(ctx);
        let mut actions = Vec::new();
        self.drain_events(ctx, &mut actions);
        self.tick_music(ctx);
        self.handle_tray(ctx, frame, &mut actions);
        if self.exiting {
            return;
        }
        self.handle_links(ctx, frame, &mut actions);
        self.finish_exit(ctx);
        self.finish_power(ctx, frame);
        if self.exiting {
            return;
        }
        if (self.hidden || self.tray_game || ctx.input(|i| i.viewport().minimized == Some(true))) && self.launch_question(&mut actions) {
            self.show_window(ctx, frame, None);
            self.steam.settings.to_main |= std::mem::take(&mut self.tray_game);
        }
        self.settle_in_tray(ctx, frame);
        if std::mem::take(&mut self.steam.settings.to_main) {
            let hidden = self.hidden;
            self.show_window(ctx, frame, None);
            if !hidden && !crate::chrome::to_front(ctx, self.tray.wayland(), egui::ViewportId::ROOT, self.window_title) {
                ctx.send_viewport_cmd(egui::ViewportCommand::RequestUserAttention(egui::UserAttentionType::Informational));
            }
        }
        if frame.is_window_attached() || self.tray.available() || self.tray_start.is_some() {
            self.tray_restore_retry_at = None;
        } else {
            let now = std::time::Instant::now();
            if self.tray_restore_retry_at.is_none_or(|retry_at| now >= retry_at) {
                self.show_window(ctx, frame, None);
                self.tray_restore_retry_at = Some(now + std::time::Duration::from_secs(1));
            }
            // If EGL failed to remap, retry without depending on the lost tray host.
            if let Some(retry_at) = self.tray_restore_retry_at {
                ctx.request_repaint_after_for(retry_at.saturating_duration_since(now), egui::ViewportId::ROOT);
            }
        }
        self.apply_actions(ctx, actions);
        let visible = !self.hidden && frame.is_window_attached();
        if crate::bigpicture::poll(self, ctx, visible) {
            self.show_window(ctx, frame, None);
            // Winit's Focus command has no implementation on Wayland.
            if self.tray.wayland() && !ctx.input(|i| i.raw.focused) {
                ctx.send_viewport_cmd(egui::ViewportCommand::RequestUserAttention(egui::UserAttentionType::Informational));
            }
        }
        crate::overlay::logic(self, ctx);
        self.notes.lock().unwrap().write(false);
    }

    fn post_frame(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        if self.tray.wayland() && frame.is_window_attached() {
            // The EGL backend may have fallen back to minimizing.
            self.hidden = false;
        }
        if finish_memory_trim(ctx, &mut self.pending_memory_trim) {
            crate::release_memory();
        }
    }

    /// Scroll faster than egui's default (Settings → Accessibility → Scroll
    /// speed). Ctrl/Cmd + wheel zooms, so those events stay as they are.
    fn raw_input_hook(&mut self, ctx: &egui::Context, raw_input: &mut egui::RawInput) {
        self.bigpicture.feed_input(raw_input);
        if raw_input.events.iter().any(|event| matches!(event, egui::Event::Touch { .. })) {
            self.bigpicture.system.mark_touchscreen();
        }
        if self.bigpicture.active {
            self.autoscroll.stop();
        }
        // A page of the website has its own use for the middle button, and its own way of scrolling.
        let on_web = crate::steam::web_page::under_pointer(self);
        if on_web {
            self.autoscroll.stop();
        }
        let autoscroll = (!self.bigpicture.active && !on_web).then_some(&mut self.autoscroll);
        scroll_input(ctx, raw_input, autoscroll, self.prefs.scroll_speed, self.prefs.smooth_scroll || on_web);
    }

    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        // Transparent so the overlay window can see through; the main window
        // paints its own background.
        [0.0, 0.0, 0.0, 0.0]
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        if self.exiting && self.hidden {
            return;
        }
        // "Limit to 60 fps" (Settings > Accessibility): at most 60 frames a
        // second, even on faster monitors. A frame that comes sooner waits
        // out the rest of its 1/60 s. Idle windows draw nothing, and slower
        // timed redraws keep their own pace.
        if self.prefs.cap_fps {
            const MIN_FRAME: std::time::Duration = std::time::Duration::from_micros(16_667);
            if let Some(last) = self.last_frame {
                let elapsed = last.elapsed();
                if elapsed < MIN_FRAME {
                    std::thread::sleep(MIN_FRAME - elapsed);
                }
            }
        }
        self.last_frame = Some(std::time::Instant::now());
        let ctx = ui.ctx().clone();
        self.sync_theme_state(&ctx);
        self.autoscroll.paint(&ctx, self.prefs.theme.accent);
        if self.applied_zoom != self.prefs.zoom {
            ctx.set_zoom_factor(self.prefs.zoom);
            self.applied_zoom = self.prefs.zoom;
        }
        // Update checks (not in demo/preview runs).
        if !self.demo {
            crate::updater::tick(self, &ctx);
        }

        let mut actions = Vec::new();
        {
            let f = *self.flags.lock().unwrap();
            self.prefs.close_to_tray = f.close_to_tray;
            self.prefs.system_title_bar = f.system_title_bar;
            crate::chrome::set_system_frame(&ctx, f.system_title_bar);
            self.prefs.web_pages = f.web_pages;
            crate::links::use_steam_pages(ui::steam(&self.prefs.theme));
            self.prefs.ask_account = f.ask_account;
            if self.prefs.bigpicture_start != f.bigpicture_start {
                self.prefs.bigpicture_start = f.bigpicture_start;
                self.prefs.bigpicture_start_explicit = true;
            }
            if self.prefs.auto_updates != f.auto_updates {
                self.client.send(Command::SetAutoDownloads(f.auto_updates));
            }
            self.prefs.auto_updates = f.auto_updates;
            self.prefs.toast_messages = f.toast_messages;
            self.prefs.toast_notifications = f.toast_notifications;
            self.prefs.notify_friend_game = f.notify_friend_game;
            self.prefs.notify_friend_online = f.notify_friend_online;
            self.prefs.notify_download = f.notify_download;
            self.prefs.scroll_speed = f.scroll_speed;
            self.prefs.smooth_scroll = f.smooth_scroll;
            self.prefs.cap_fps = f.cap_fps;
            self.prefs.still_room_effects = f.still_room_effects;
            crate::steam::effects::hold(&ctx, f.still_room_effects);
            if self.prefs.startup_status != f.startup_status {
                self.prefs.startup_status = f.startup_status;
                client::set_startup_status(f.startup_status);
            }
            self.prefs.drm_host_ack = f.drm_host_ack;
            self.prefs.overlay_enabled = f.overlay_enabled;
            if self.prefs.overlay_keys != f.overlay_keys {
                self.prefs.overlay_keys = f.overlay_keys;
                self.overlay.set_keys(f.overlay_keys);
            }
            self.prefs.fps_counter = f.fps_counter;
            self.prefs.fps_high_contrast = f.fps_high_contrast;
            self.prefs.show_whats_new = f.show_whats_new;
            self.prefs.steam_profile_ui = f.steam_profile_ui;
            #[cfg(not(windows))]
            {
                self.prefs.precompile_shaders = client::shaders::precompile();
            }
            if self.prefs.cloud != f.cloud {
                self.prefs.cloud = f.cloud;
                self.client.send(Command::CloudSettings { steam_root: Some(self.local.steam_root.clone()), disabled: if f.cloud { vec![] } else { self.state.apps.as_ref().map(|a| a.keys().copied().collect()).unwrap_or_default() } });
            }
        }
        self.sync_client_preferences(false);
        self.drain_events(&ctx, &mut actions);
        crate::parental::begin(self, &ctx);
        self.taskbar.update(&self.state.downloads);
        self.handle_tray(&ctx, frame, &mut actions);
        if self.exiting && self.hidden {
            return;
        }
        self.handle_links(&ctx, frame, &mut actions);

        // Closing the window hides it in the tray (like Steam) unless "Exit" was chosen.
        // With no tray icon (e.g. GNOME without the AppIndicator extension), closing quits.
        let signed_in_now = self.state.phase == Phase::LoggedIn;
        if self.tray.available() && ctx.input(|i| i.viewport().close_requested()) && self.prefs.close_to_tray && signed_in_now && !self.exiting {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.hide_to_tray(&ctx);
        } else if ctx.input(|i| i.viewport().close_requested()) && !self.exiting {
            // Closing for real, unless there is a question or something to wait for.
            self.request_exit(&ctx);
            if !self.exiting {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            }
        }
        let exit_asked = self.confirm_exit || self.exit_wait.is_some();
        ui::widgets::show_focus(&ctx, self.bigpicture.active);
        if self.bigpicture.active && self.bigpicture.launch_dialog {
            crate::bigpicture::select_once(&ctx);
        }
        self.exit_dialog(&ctx);
        // The sign-out was in the settings, which close: the sign-in takes their place.
        if !signed_in_now && self.steam.settings.signed_out() {
            self.show_window(&ctx, frame, None);
        }
        let visible = !self.hidden && frame.is_window_attached();
        if !visible {
            // Keep the friends window, overlay and notifications alive while hidden.
            if !self.tray.wayland() {
                ctx.send_viewport_cmd(egui::ViewportCommand::RequestPaintWhileHidden);
            }
            crate::friends_window::show(self, &ctx, &mut actions);
            crate::steam::windows(self, &ctx, &mut actions);
            crate::overlay::show(self, &ctx, &mut actions);
            crate::launch_popup::show(self, &ctx);
            crate::tray::show(self, &ctx);
            crate::steam::web_page::end(self);
            let env = Env {
                state: &self.state,
                local: &self.local,
                theme: &self.prefs.theme,
                zoom: self.prefs.zoom,
                client: &self.client,
                actions: &mut actions,
            };
            self.registry.tick(env);
            self.apply_actions(&ctx, actions);
            return;
        }

        let launch_dialog = self.launch_question(&mut actions);
        // `exit_asked`: the key that has just closed one of these is not for the page behind it too.
        self.bigpicture.launch_dialog = launch_dialog || self.parental.asks() || exit_asked || self.confirm_exit || self.exit_wait.is_some();
        let big_picture = self.bigpicture.active;
        let fullscreen = big_picture && !self.bigpicture.is_windowed();

        // Mouse back/forward buttons.
        let (b, f) = ctx.input(|i| (i.pointer.button_pressed(egui::PointerButton::Extra1), i.pointer.button_pressed(egui::PointerButton::Extra2)));
        if !big_picture {
            if b {
                self.go_back();
            }
            if f {
                self.go_forward();
            }
        }

        let signed_in = self.state.phase == Phase::LoggedIn;
        let deck_window = big_picture && self.bigpicture.is_deck_preview() && self.bigpicture.is_windowed();
        let mode = if deck_window {
            WindowMode::DeckPreview
        } else if big_picture {
            WindowMode::Main
        } else if signed_in {
            if self.prefs.small_mode { WindowMode::Small } else { WindowMode::Main }
        } else if crate::login::wants_splash(self) {
            WindowMode::Splash
        } else if crate::login::wants_tall_window(self) {
            WindowMode::SignInTall
        } else {
            WindowMode::SignIn
        };
        let monitor_size = ctx.input(|i| i.viewport().monitor_size);
        let (_, least_size, _) = window_size(WindowMode::Main, ui::steam(&self.prefs.theme));
        if fullscreen {
            if self.window_mode.take().is_some() {
                // A fixed-size login window leaves size constraints behind on Wayland.
                ctx.send_viewport_cmd(egui::ViewportCommand::MaxInnerSize(egui::vec2(16384.0, 16384.0)));
                ctx.send_viewport_cmd(egui::ViewportCommand::MinInnerSize(egui::vec2(2.0, 1.0)));
                ctx.send_viewport_cmd(egui::ViewportCommand::Resizable(true));
            }
            self.pending_size = None;
            self.center_window = None;
            self.monitor_clamped = false;
        } else if self.window_mode != Some(mode) {
            self.window_mode = Some(mode);
            self.least_size = least_size;
            let steam = ui::steam(&self.prefs.theme);
            // Steam names this window by what is in it.
            self.window_title = if mode == WindowMode::Small && steam { i18n::t!("Aurora Games List") } else { i18n::BRAND };
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(self.window_title.into()));
            let (base_size, base_min, resizable) = window_size(mode, steam);
            let desired = if mode == WindowMode::Main { at_least(self.prefs.win_size.unwrap_or(base_size), base_min) } else { base_size };
            let (size, min) = match monitor_size {
                Some(mon) => {
                    self.monitor_clamped = true;
                    clamp_window_to_monitor(desired, base_min, [mon.x, mon.y])
                }
                None => {
                    self.monitor_clamped = false;
                    (desired, base_min)
                }
            };
            // winit (Wayland) pins max_size to the previous window size whenever
            // Resizable(false) was active: always unpin MaxInnerSize and
            // Resizable(true) BEFORE sending a new MinInnerSize / InnerSize (even
            // between two non-resizable modes like SignIn -> SignInTall), or
            // setting MinInnerSize > old max_size triggers Wayland protocol error 2.
            ctx.send_viewport_cmd(egui::ViewportCommand::MaxInnerSize(egui::vec2(16384.0, 16384.0)));
            ctx.send_viewport_cmd(egui::ViewportCommand::Resizable(true));
            ctx.send_viewport_cmd(egui::ViewportCommand::MinInnerSize(min.into()));
            // Main: restore the last size/position/maximized. Sign-in and
            // splash: always small and centered on the main display.
            if mode == WindowMode::Main && self.prefs.win_maximized {
                ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(size.into()));
                ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(true));
                self.center_window = None;
                self.pending_size = None;
            } else {
                ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(false));
                ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(size.into()));
                self.pending_size = Some((size, resizable, 0));
                // Restore a saved main-window position, else center once the
                // monitor size is known (it can be unknown on this frame).
                match (mode, self.prefs.win_pos, monitor_size) {
                    (WindowMode::Main, Some(pos), Some(mon)) => {
                        let clamped = clamp_position_to_monitor(pos, size, [mon.x, mon.y]);
                        ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(clamped.into()));
                    }
                    (WindowMode::Main, Some(pos), None) => ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(pos.into())),
                    _ => self.center_window = Some(size),
                }
            }
        } else if mode == WindowMode::Main && self.least_size != least_size {
            // Another theme in the same window: the Steam interface needs more room than the others.
            self.least_size = least_size;
            let (now, maximized) = ctx.input(|i| (i.viewport().inner_rect.map(|r| [r.width(), r.height()]), i.viewport().maximized.unwrap_or(false)));
            let min = monitor_size.map_or(least_size, |mon| clamp_window_to_monitor(least_size, least_size, [mon.x, mon.y]).1);
            ctx.send_viewport_cmd(egui::ViewportCommand::MinInnerSize(min.into()));
            if let Some(now) = now.filter(|now| !maximized && at_least(*now, min) != *now) {
                ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(at_least(now, min).into()));
            }
        } else if !self.monitor_clamped
            && let Some(mon) = monitor_size
        {
            // Monitor dimensions arrived after the initial mode setup (common on X11/Wayland):
            // ensure the floating window fits inside the monitor's safe work area (e.g. 1280×800 + KDE panel).
            self.monitor_clamped = true;
            let maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
            if !maximized {
                let current = self
                    .pending_size
                    .map(|(s, _, _)| s)
                    .or_else(|| ctx.input(|i| i.viewport().inner_rect.map(|r| [r.width(), r.height()])))
                    .unwrap_or([1440.0, 900.0]);
                let (_, base_min, resizable) = window_size(mode, ui::steam(&self.prefs.theme));
                let (clamped_size, clamped_min) = clamp_window_to_monitor(current, base_min, [mon.x, mon.y]);
                if clamped_size != current {
                    ctx.send_viewport_cmd(egui::ViewportCommand::MaxInnerSize(egui::vec2(16384.0, 16384.0)));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Resizable(true));
                    ctx.send_viewport_cmd(egui::ViewportCommand::MinInnerSize(clamped_min.into()));
                    ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(clamped_size.into()));
                    self.pending_size = Some((clamped_size, resizable, 0));
                    self.center_window = Some(clamped_size);
                }
            }
        }
        // The compositor ignores a new size while the window is still
        // maximized (it starts that way when the last session ended
        // maximized): ask again until the window has it, then lock it.
        if let Some((size, resizable, tries)) = self.pending_size {
            let (now, maximized) = ctx.input(|i| (i.viewport().inner_rect.map(|r| r.size()), i.viewport().maximized.unwrap_or(false)));
            let done = now.is_some_and(|s| (s - egui::Vec2::from(size)).abs().max_elem() < 2.0);
            if done || tries >= 120 {
                // A window that never got its size must not be held at the wrong one.
                if !resizable && done {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Resizable(false));
                }
                self.pending_size = None;
            } else {
                if maximized {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(false));
                } else if tries % 10 == 9 {
                    ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(size.into()));
                }
                self.pending_size = Some((size, resizable, tries + 1));
                ctx.request_repaint_after(std::time::Duration::from_millis(16));
            }
        }
        // Center when a size is pending and the monitor size has arrived.
        if let (Some(size), Some(monitor)) = (self.center_window, monitor_size) {
            let pos = center_in_work_area(size, [monitor.x, monitor.y]);
            ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(pos.into()));
            self.center_window = None;
        }
        // Remember the main window's geometry for next time.
        if mode == WindowMode::Main && !big_picture && self.pending_size.is_none() {
            ctx.input(|i| {
                let vp = i.viewport();
                // Right after sign-in the window is still sign-in sized for a
                // few frames: don't take that for the main window's size.
                if vp.fullscreen == Some(true) || vp.inner_rect.is_none_or(|r| r.width() < 800.0 || r.height() < 500.0) {
                    return;
                }
                self.prefs.win_maximized = vp.maximized.unwrap_or(false);
                if !self.prefs.win_maximized && !vp.minimized.unwrap_or(false) {
                    if let Some(r) = vp.outer_rect {
                        self.prefs.win_pos = Some([r.min.x, r.min.y]);
                    }
                    if let Some(r) = vp.inner_rect {
                        self.prefs.win_size = Some([r.width(), r.height()]);
                    }
                }
            });
        }
        if big_picture && signed_in {
            crate::bigpicture::show(self, ui, &mut actions);
            crate::friends_window::show(self, &ctx, &mut actions);
            crate::steam::windows(self, &ctx, &mut actions);
            crate::overlay::show(self, &ctx, &mut actions);
            if !launch_dialog {
                crate::launch_popup::show(self, &ctx);
            }
            crate::tray::show(self, &ctx);
        } else if big_picture {
            crate::bigpicture::show_login(self, ui);
            crate::tray::show(self, &ctx);
        } else if signed_in {
            if self.prefs.small_mode {
                crate::shell::show_small_mode(self, ui, &mut actions);
            } else {
                let snapshot = self.resolved_snapshot.take();
                let bg_tex = self.bg_tex.as_ref().map(|(_, _, h)| h.clone());
                let logo_tex = self.logo_tex.as_ref().map(|(_, _, h)| h.clone());
                let now = ctx.input(|i| i.time);
                let (has_bg_script, has_chrome_script) = {
                    let st = self.themes.lock().unwrap();
                    match st.manager.resolved.as_ref().and_then(|r| r.script.as_ref()) {
                        Some(s) => (s.has_background(), s.has_chrome()),
                        None => (false, false),
                    }
                };
                let bg_script = has_bg_script.then(|| (self.themes.clone(), self.prefs.theme.clone()));
                let mut bg_hook = move |painter: &egui::Painter, rect: egui::Rect| {
                    let cmds = {
                        let Some((themes, theme)) = &bg_script else { return };
                        let mut st = themes.lock().unwrap();
                        if let Some(script) = st.manager.resolved.as_mut().and_then(|r| r.script.as_mut()) {
                            script.paint_background(rect.width(), rect.height(), now, theme)
                        } else {
                            Vec::new()
                        }
                    };
                    themes::paint_draw_cmds(painter, rect, &cmds);
                };
                let chrome_script = has_chrome_script.then(|| (self.themes.clone(), self.prefs.theme.clone()));
                let mut chrome_hook = move |painter: &egui::Painter, rect: egui::Rect| {
                    let cmds = {
                        let Some((themes, theme)) = &chrome_script else { return };
                        let mut st = themes.lock().unwrap();
                        if let Some(script) = st.manager.resolved.as_mut().and_then(|r| r.script.as_mut()) {
                            script.paint_chrome(rect.width(), rect.height(), now, theme)
                        } else {
                            Vec::new()
                        }
                    };
                    themes::paint_draw_cmds(painter, rect, &cmds);
                };
                crate::shell::show_with_theme(
                    self,
                    ui,
                    &mut actions,
                    snapshot.as_ref(),
                    bg_tex.as_ref(),
                    logo_tex.as_ref(),
                    has_bg_script.then_some(&mut bg_hook as &mut dyn FnMut(&egui::Painter, egui::Rect)),
                    has_chrome_script.then_some(&mut chrome_hook as &mut dyn FnMut(&egui::Painter, egui::Rect)),
                );
                self.resolved_snapshot = snapshot;
            }
            crate::shell::activate_dialog(self, &ctx);
            crate::shell::friend_dialogs(self, &ctx);
            crate::friends_window::show(self, &ctx, &mut actions);
            crate::steam::windows(self, &ctx, &mut actions);
            crate::overlay::show(self, &ctx, &mut actions);
            if !launch_dialog {
                crate::launch_popup::show(self, &ctx);
            }
            crate::tray::show(self, &ctx);
        } else {
            crate::login::show(self, ui);
            crate::tray::show(self, &ctx);
        }
        crate::links::follow(&ctx, &mut actions);
        crate::steam::web_page::follow(self);

        let env = Env {
            state: &self.state,
            local: &self.local,
            theme: &self.prefs.theme,
            zoom: self.prefs.zoom,
            client: &self.client,
            actions: &mut actions,
        };
        if signed_in {
            let answer = self.registry.with_ext::<crate::builtin::library::Library, _>("library", env, |lib, cx| {
                lib.background_dialogs(ui, cx, big_picture);
                (lib.launch_answer.take(), lib.wants_main_window())
            });
            let (answer, to_main) = answer.unwrap_or_default();
            if to_main {
                self.steam.settings.to_main = true;
                ctx.request_repaint_of(egui::ViewportId::ROOT);
            }
            if let Some((app_id, starts)) = answer {
                crate::launch_popup::answered(&mut self.launch_popup, ctx.input(|i| i.time), app_id, starts);
            }
            self.web_game_question(&ctx);
            self.anti_cheat_notice(&ctx, &mut actions);
            crate::builtin::tools::notice(self, &ctx);
            self.shared_copy_question(&ctx);
            self.old_saves_question(&ctx);
            crate::agreement::question(self, &ctx);
            crate::parental::show(self, &ctx, crate::parental::Place::Main, &mut actions);
            if let Some((app_id, key)) = crate::steam::launch_choice::question(self, &ctx) {
                let env = Env {
                    state: &self.state, local: &self.local, theme: &self.prefs.theme,
                    zoom: self.prefs.zoom, client: &self.client, actions: &mut actions,
                };
                self.registry.with_ext::<crate::builtin::library::Library, _>("library", env, |lib, _| lib.keep_launch_entry(app_id, key));
            }
        }
        let env = Env {
            state: &self.state, local: &self.local, theme: &self.prefs.theme,
            zoom: self.prefs.zoom, client: &self.client, actions: &mut actions,
        };
        self.registry.tick(env);
        self.apply_actions(&ctx, actions);
        let keyboard_open = big_picture && if signed_in {
            !launch_dialog && self.bigpicture.osk_open()
        } else {
            self.login.bp_osk_open
        };
        let desktop_osk_open = !signed_in && !big_picture && crate::login::desktop_osk_visible(self);
        let want_ime = !(keyboard_open || desktop_osk_open);
        if self.last_ime_allowed != Some(want_ime) {
            ctx.send_viewport_cmd(egui::ViewportCommand::IMEAllowed(want_ime));
            self.last_ime_allowed = Some(want_ime);
        }
        let keyboard_inset = if keyboard_open {
            self.bigpicture.keyboard_inset(&ctx, ui.max_rect(), self.prefs.bigpicture_scale)
        } else {
            0.0
        };
        if signed_in {
            for text in std::mem::take(&mut self.late_news) {
                self.toast(ctx.input(|i| i.time), text, "");
            }
        }
        crate::shell::toasts(self, &ctx, keyboard_inset);
        crate::builtin::chat_render::show_lightbox(&ctx, &self.prefs.theme);
        if !big_picture || self.bigpicture.is_windowed() {
            if signed_in || self.bigpicture.is_windowed() {
                crate::chrome::resize_handles(&ctx);
                // Steam's bottom bar draws its own, under the veil of a dialog.
                if !ui::steam(&self.prefs.theme) || big_picture || self.prefs.small_mode {
                    crate::chrome::resize_grip(&ctx, &self.prefs.theme);
                }
            }
            crate::chrome::border(&ctx, &self.prefs.theme);
        }
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        self.notes.lock().unwrap().write(true);
        self.sync_client_preferences(true);
        self.prefs.steam_profile_ui = self.flags.lock().unwrap().steam_profile_ui;
        self.prefs.ext_data = self.registry.save_all().into_iter().collect();
        eframe::set_value(storage, "prefs", &self.prefs);
        // eframe restores its own "window" entry even with persist_window
        // off; an old maximized one reopened sign-in full screen. Blank it.
        storage.set_string("window", String::new());
    }

    /// Dropping a tokio runtime waits for every blocking task to return: a
    /// running game's wait, a verify, the headless Steam host. Closing then
    /// left an invisible process behind, and the next launch handed itself to
    /// that stuck copy. Give the tasks a moment and stop waiting for them.
    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        if let Some(mut watcher) = self.native_appearance.take() {
            watcher.shutdown();
        }
        let idle = tokio::runtime::Builder::new_current_thread().build().expect("tokio runtime");
        std::mem::replace(&mut self._rt, idle).shutdown_timeout(std::time::Duration::from_secs(2));
    }
}

/// Window size and style for each stage, like Steam's separate windows.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum WindowMode {
    /// Small "signing in" splash.
    Splash,
    SignIn,
    /// Sign-in window expanded vertically to hold the built-in touch OSK.
    SignInTall,
    /// Windowed Steam Deck preview (`--steam-deck=window`, 1280×800).
    DeckPreview,
    Main,
    Small,
}

/// The size of a window at first, its smallest one, and whether it can be resized.
fn window_size(mode: WindowMode, steam: bool) -> ([f32; 2], [f32; 2], bool) {
    use crate::steam::{login, shell, small_mode};
    match mode {
        WindowMode::Main if steam => (shell::FIRST_SIZE, shell::LEAST_SIZE, true),
        WindowMode::Small if steam => (small_mode::FIRST_SIZE, small_mode::LEAST_SIZE, true),
        WindowMode::SignIn | WindowMode::Splash if steam => (login::SIZE, login::SIZE, false),
        WindowMode::SignInTall if steam => (login::TALL, login::TALL, false),
        WindowMode::Main => ([1440.0, 900.0], [900.0, 580.0], true),
        // `--steam-deck=window` previews Steam Deck's native 1280×800 geometry.
        WindowMode::DeckPreview => ([1280.0, 800.0], [900.0, 580.0], true),
        WindowMode::Small => ([380.0, 620.0], [280.0, 420.0], true),
        // Small, compact sign-in and splash windows, like Steam's.
        WindowMode::SignIn => ([560.0, 400.0], [560.0, 400.0], false),
        // Expanded sign-in window when the built-in touch OSK is open.
        WindowMode::SignInTall => ([720.0, 690.0], [600.0, 600.0], false),
        WindowMode::Splash => ([380.0, 250.0], [380.0, 250.0], false),
    }
}

/// What to tell when somebody kicks me out of a group chat or bans me from it: a
/// title and a text. The news can come twice, and the first one takes the group
/// away. Called before the event changes the state.
fn put_out(state: &State, e: &Event) -> Option<(&'static str, String)> {
    let (group, change) = match e {
        Event::ChatGroupRemoved { group_id, change } => (group_id, *change),
        Event::GroupMemberChanged { group_id, member, change } if member.steam_id == state.steam_id => (group_id, *change),
        _ => return None,
    };
    let name = state.group_display_name(state.chat_groups.get(group)?);
    match change {
        3 => Some((i18n::t!("Kicked!"), i18n::t!("Someone kicked you out of the chat '{name}'", name = name))),
        10 => Some((i18n::t!("Banned!"), i18n::t!("Someone banned you from the chat '{name}'", name = name))),
        _ => None,
    }
}

/// Whether what is open about friends belongs to an account that this event
/// signs out or replaces. A connection that comes back signs in the same one.
fn other_account(state: &State, e: &Event) -> bool {
    match e {
        Event::LoggedOut { .. } | Event::LoginFailed(_) => true,
        Event::LoggedIn { steam_id, .. } => state.steam_id != *steam_id,
        _ => false,
    }
}

/// Safe usable work-area bounds for a floating window on `monitor`, leaving
/// breathing room around all edges and room for desktop panels/taskbars (e.g.
/// KDE Plasma's ~48px panel on Steam Deck's 1280×800 screen).
fn safe_work_area(monitor: [f32; 2]) -> [f32; 2] {
    let margin_x = (monitor[0] * 0.05).max(48.0);
    let margin_y = (monitor[1] * 0.08).max(64.0);
    [
        (monitor[0] - margin_x).max(320.0).min(monitor[0]),
        (monitor[1] - margin_y).max(240.0).min(monitor[1]),
    ]
}

/// `size`, or `min` where it is larger.
fn at_least(size: [f32; 2], min: [f32; 2]) -> [f32; 2] {
    [size[0].max(min[0]), size[1].max(min[1])]
}

/// Clamp a desired window size and minimum size to fit comfortably inside `monitor`.
fn clamp_window_to_monitor(size: [f32; 2], min: [f32; 2], monitor: [f32; 2]) -> ([f32; 2], [f32; 2]) {
    let safe = safe_work_area(monitor);
    let clamped_size = [size[0].min(safe[0]).round(), size[1].min(safe[1]).round()];
    let clamped_min = [min[0].min(clamped_size[0]).round(), min[1].min(clamped_size[1]).round()];
    (clamped_size, clamped_min)
}

/// Center `size` inside the safe work area (leaving extra space at the bottom for a taskbar).
fn center_in_work_area(size: [f32; 2], monitor: [f32; 2]) -> [f32; 2] {
    let safe = safe_work_area(monitor);
    let x = ((monitor[0] - size[0]) * 0.5).max(0.0).round();
    let y = ((safe[1] - size[1]) * 0.5 + 12.0).clamp(0.0, (monitor[1] - size[1]).max(0.0)).round();
    [x, y]
}

/// Clamp a restored outer window position so the window stays visible inside `monitor`.
fn clamp_position_to_monitor(pos: [f32; 2], size: [f32; 2], monitor: [f32; 2]) -> [f32; 2] {
    let safe = safe_work_area(monitor);
    let max_x = (monitor[0] - size[0]).max(0.0);
    let max_y = (safe[1] - size[1]).max(0.0);
    [pos[0].clamp(0.0, max_x).round(), pos[1].clamp(0.0, max_y).round()]
}

fn snapshot_resolved(res: &themes::ResolvedTheme) -> themes::ResolvedTheme {
    themes::ResolvedTheme {
        meta: res.meta.clone(),
        dir: res.dir.clone(),
        theme: res.theme.clone(),
        layout: res.layout.clone(),
        custom_fonts: None,
        background_path: res.background_path.clone(),
        background_fit: res.background_fit,
        background_opacity: res.background_opacity,
        background_tint: res.background_tint,
        logo_path: res.logo_path.clone(),
        script: None,
        script_error: res.script_error.clone(),
    }
}

fn sync_texture(
    ctx: &egui::Context,
    slot: &mut Option<(PathBuf, egui::TextureWrapMode, egui::TextureHandle)>,
    path: Option<&std::path::Path>,
    wrap_mode: egui::TextureWrapMode,
    name: &str,
) {
    const MAX_THEME_IMG_DIM: u32 = 8192;
    const MAX_THEME_IMG_ALLOC: u64 = 64 << 20;
    match path {
        None => {
            *slot = None;
        }
        Some(p) => {
            if slot.as_ref().is_some_and(|(cached, w, _)| cached.as_path() == p && *w == wrap_mode) {
                return;
            }
            if std::fs::symlink_metadata(p).is_err_and(|_| true)
                || std::fs::symlink_metadata(p).is_ok_and(|m| m.file_type().is_symlink() || !m.is_file())
            {
                tracing::warn!("theme image {}: refused non-regular file or symlink", p.display());
                *slot = None;
                return;
            }
            let mut limits = image::Limits::default();
            limits.max_image_width = Some(MAX_THEME_IMG_DIM);
            limits.max_image_height = Some(MAX_THEME_IMG_DIM);
            limits.max_alloc = Some(MAX_THEME_IMG_ALLOC);
            let decoded = image::ImageReader::open(p)
                .map_err(|e| e.to_string())
                .and_then(|r| r.with_guessed_format().map_err(|e| e.to_string()))
                .and_then(|mut r| {
                    r.limits(limits);
                    r.decode().map_err(|e| e.to_string())
                });
            match decoded {
                Ok(img) => {
                    let rgba = img.to_rgba8();
                    let size = [rgba.width() as usize, rgba.height() as usize];
                    let color_img = egui::ColorImage::from_rgba_unmultiplied(size, rgba.as_raw());
                    let opts = egui::TextureOptions {
                        wrap_mode,
                        ..egui::TextureOptions::LINEAR
                    };
                    let handle = ctx.load_texture(name, color_img, opts);
                    *slot = Some((p.to_path_buf(), wrap_mode, handle));
                }
                Err(e) => {
                    tracing::warn!("theme image {}: {e}", p.display());
                    *slot = None;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Action, put_by, put_out, ChatTarget, Event, ExitWait, News, Power, Prefs, State, Toast, Way, clamp_position_to_monitor, clamp_window_to_monitor, other_account, safe_work_area, still_run, wants_window, way};

    #[test]
    fn a_message_takes_the_place_of_the_last_one_in_its_chat() {
        let mut toasts = Vec::new();
        let mut say = |now: f64, to: Option<ChatTarget>, text: &str, join: bool| {
            let news = to.map_or(News::Text, |to| News::Message { from: 7, to, text: text.into() });
            let serial = toasts.last().map_or(0, |t: &Toast| t.serial + 1);
            Toast { title: text.into(), body: String::new(), since: now, until: now + Toast::TIME, news, serial }.add(&mut toasts, join);
            toasts.iter().map(|t| (t.title.clone(), t.since, t.until)).collect::<Vec<_>>()
        };
        let (ferris, group) = (Some(ChatTarget::Friend(7)), Some(ChatTarget::Group(7)));
        say(0.0, ferris, "one", true);
        say(1.0, None, "saved", true);
        say(2.0, None, "saved", true);
        let seen = say(3.0, ferris, "two", true);
        // It stays where it is, does not slide in again and has its time anew.
        assert_eq!(seen[0], ("two".into(), 0.0, 8.0));
        assert_eq!(seen.len(), 3, "a text of Aurora's own never joins: {seen:?}");
        assert_eq!(say(4.0, group, "another chat", true).len(), 4);
        assert_eq!(say(8.5, ferris, "after it was gone", true).len(), 5);
        assert_eq!(say(8.6, ferris, "the other interfaces", false).len(), 6);
    }

    #[test]
    fn a_finished_download_is_told_in_a_game() {
        let (download, friend) = (News::Download(620), News::Friend(7, crate::notify::FriendNews::CameOnline));
        for hidden in [false, true] {
            assert_eq!(way(&download, true, hidden, true), Some(Way::Window));
            assert_eq!(way(&download, true, hidden, false), None, "the library does it");
            assert_eq!(way(&friend, true, hidden, true), None);
            assert_eq!(way(&friend, false, hidden, true), Some(if hidden { Way::Desktop } else { Way::Window }));
        }
    }

    #[test]
    fn an_exit_waits_for_saves_but_not_for_ever() {
        let (t0, s) = (std::time::Instant::now(), std::time::Duration::from_secs);
        let mut state = State::default();
        let sent = Event::CloudReport { report: model::CloudReport { app_id: 620, ..Default::default() }, held_launch: None };
        let wait = ExitWait { since: t0, power: None, update: false, closed: Some(Vec::new()) };
        let off = ExitWait { power: Some(Power::TurnOff), ..wait.clone() };
        assert_eq!((wait.title(), wait.skip(), off.title(), off.skip()), ("Shutdown", "Exit Now", "Turn Off System", "Turn Off System"));
        assert!(wait.over(&state, &[], t0), "nothing is on its way");
        // The page of a game looks at the cloud: nothing would be lost.
        state.apply(&Event::CloudSyncing { app_id: 440, sends: false });
        assert!(wait.over(&state, &[], t0));
        state.apply(&Event::CloudSyncing { app_id: 620, sends: true });
        assert!(!wait.over(&state, &[], t0 + ExitWait::LIMIT - s(1)));
        assert!(wait.over(&state, &[], t0 + ExitWait::LIMIT));
        state.apply(&sent);
        assert!(wait.over(&state, &[], t0));

        // Until it is known which games run.
        assert!(!ExitWait { closed: None, ..wait.clone() }.over(&state, &[], t0));
        // Games have closed, also one that an earlier Aurora has started, and the
        // session hasn't noticed yet.
        state.apply(&Event::GameStarted { app_id: 620 });
        assert!(wait.over(&state, &[620, 440], t0), "nobody waits for a game that runs");
        let wait = ExitWait { closed: Some(vec![620, 440]), ..wait };
        assert!(!wait.over(&state, &[620, 440], t0 + s(1)) && wait.over(&state, &[620, 440], t0 + ExitWait::LIMIT));
        for event in [Event::CloudSyncing { app_id: 620, sends: true }, Event::GameStopped { app_id: 620 }] {
            state.apply(&event);
            assert!(!wait.over(&state, &[620, 440], t0 + s(2)));
        }
        state.apply(&sent);
        assert!(!wait.over(&state, &[440], t0 + s(3)), "the other one is still to come");
        assert!(wait.over(&state, &[], t0 + s(4)));
    }

    #[test]
    fn turning_off_closes_the_game_and_waits_for_its_saves() {
        let know = |power, games: &[(model::AppId, bool)]| {
            let mut wait = ExitWait { since: std::time::Instant::now(), power, update: false, closed: None };
            let stop = wait.know(games, Some(620));
            (wait.closed.unwrap(), stop)
        };
        for power in [Power::TurnOff, Power::Restart] {
            assert_eq!(know(Some(power), &[(620, true)]), (vec![620], Some(620)));
            assert_eq!(know(Some(power), &[(620, false), (440, false)]), (vec![620, 440], None), "they have closed by themselves");
            assert_eq!(know(Some(power), &[(620, true), (440, true)]), (vec![620], Some(620)));
            assert_eq!(know(Some(power), &[]), (vec![], None), "nothing runs, or the official client sends the saves");
        }
        for power in [None, Some(Power::Suspend)] {
            assert_eq!(know(power, &[(620, true)]), (vec![], None), "the game goes on");
            assert_eq!(know(power, &[(620, false), (440, true)]), (vec![620], None));
        }
        // A later look: 620 had only begun to start, or was told to close.
        for (power, left) in [(None, vec![440]), (Some(Power::TurnOff), vec![620, 440])] {
            let mut wait = ExitWait { since: std::time::Instant::now(), power, update: false, closed: Some(vec![620, 440]) };
            assert_eq!(wait.know(&[(620, true), (440, false)], Some(620)), None);
            assert_eq!(wait.closed, Some(left));
        }
    }

    #[test]
    fn the_end_of_a_move_waits_until_somebody_can_read_it() {
        let toast = |text: &str| Action::Toast(text.into());
        for told in [false, true] {
            let mut actions = vec![toast("before"), toast("moved"), Action::ReloadLocal, toast("some files are left")];
            let mut said = Vec::new();
            let late = put_by(&mut actions, 1, |text| told && { said.push(text.to_owned()); true });
            assert!(matches!(&actions[..], [Action::Toast(text), Action::ReloadLocal] if text == "before"));
            let texts = ["moved", "some files are left"].map(String::from);
            assert_eq!((said, late), if told { (texts.to_vec(), vec![]) } else { (vec![], texts.to_vec()) });
        }
    }

    #[test]
    fn the_question_before_exiting_ends_with_its_game() {
        let mut state = State::default();
        let run = |state: &State| still_run(&[620, 440], state).collect::<Vec<_>>();
        state.apply(&Event::GameStarted { app_id: 620 });
        assert_eq!(run(&state), [620, 440], "also the one that isn't the last that was started");
        state.apply(&Event::CloudSyncing { app_id: 440, sends: true });
        assert_eq!(run(&state), [620]);
        state.apply(&Event::CloudSyncing { app_id: 620, sends: true });
        assert!(run(&state).is_empty());
    }

    #[test]
    fn a_later_start_calls_the_exit_off() {
        let start = |arg: &str| crate::links::LinkRequest { arg: arg.into(), activation_token: None };
        let mut exit = Some(ExitWait { since: std::time::Instant::now(), power: None, update: false, closed: None });
        assert!(!wants_window(&start("tray"), &mut exit) && exit.is_some(), "the desktop starts it without a window");
        assert!(wants_window(&start("show"), &mut exit) && exit.is_none());
    }

    #[test]
    fn being_put_out_of_a_group_is_told_once() {
        let member = |steam_id| model::ChatGroupMember { steam_id, ..Default::default() };
        let changed = |steam_id, change| Event::GroupMemberChanged { group_id: 7, member: member(steam_id), change };
        let mut state = State { steam_id: 1, ..Default::default() };
        state.chat_groups.insert(7, model::ChatGroup { id: 7, name: "Squad".into(), members: vec![member(1), member(2)], ..Default::default() });
        assert_eq!(put_out(&state, &Event::ChatGroupRemoved { group_id: 7, change: 2 }), None, "I left");
        assert_eq!(put_out(&state, &changed(2, 3)), None, "somebody else");
        assert_eq!(put_out(&state, &Event::ChatGroupRemoved { group_id: 7, change: 10 }), Some(("Banned!", "Someone banned you from the chat 'Squad'".to_owned())));
        let first = changed(1, 3);
        assert_eq!(put_out(&state, &first), Some(("Kicked!", "Someone kicked you out of the chat 'Squad'".to_owned())));
        state.apply(&first);
        assert_eq!(put_out(&state, &Event::ChatGroupRemoved { group_id: 7, change: 3 }), None);
    }

    #[test]
    fn open_chats_go_with_their_account() {
        let login = |steam_id| Event::LoggedIn { steam_id, account: "a".into() };
        let mut state = State::default();
        state.apply(&login(7));
        assert!(!other_account(&state, &login(7)), "the connection came back");
        assert!(other_account(&state, &login(8)));
        assert!(other_account(&state, &Event::LoggedOut { reason: String::new() }));
        assert!(!other_account(&state, &Event::Friends(vec![])));
    }

    #[test]
    fn steam_deck_1280x800_window_clamping_clears_kde_taskbar() {
        let deck = [1280.0, 800.0];
        let safe = safe_work_area(deck);
        assert!(safe[0] <= 1232.0 && safe[0] >= 1200.0, "safe width {safe:?}");
        assert!(safe[1] <= 752.0 && safe[1] >= 720.0, "safe height {safe:?}");

        let (size, min) = clamp_window_to_monitor([1440.0, 900.0], [900.0, 580.0], deck);
        assert!(size[0] <= 1232.0 && size[1] <= 752.0, "clamped main size {size:?}");
        assert!(min[0] <= size[0] && min[1] <= size[1], "min {min:?} must fit size {size:?}");

        let (desktop_size, _) = clamp_window_to_monitor([1440.0, 900.0], [900.0, 580.0], [1920.0, 1080.0]);
        assert_eq!(desktop_size, [1440.0, 900.0]);

        let pos = clamp_position_to_monitor([500.0, 400.0], size, deck);
        assert!(pos[0] + size[0] <= deck[0]);
        assert!(pos[1] + size[1] <= safe[1]);
    }

    #[test]
    fn settings_from_before_the_web_window_keep_the_browser() {
        use crate::links::WebPages;
        let read = |saved: &str| serde_json::from_str::<Prefs>(saved).unwrap().web_pages;
        assert_eq!((read("{}"), read(r#"{"web_pages":"Own"}"#)), (WebPages::Browser, WebPages::Own));
        assert_eq!(Prefs::default().web_pages, WebPages::Own);
    }

    #[test]
    fn prefs_controller_defaults_and_roundtrip() {
        let legacy: Prefs = serde_json::from_str("{}").unwrap();
        assert!(legacy.controller.families.xbox);
        assert!(legacy.controller.families.playstation);
        assert!(legacy.controller.families.switch_pro);
        assert!(legacy.controller.families.generic);
        assert_eq!(legacy.controller.calibration, client::PadCalibration::default());
        assert!(legacy.controller_bindings.is_empty());

        let mut prefs = Prefs::default();
        prefs.controller.families.xbox = false;
        prefs.controller.families.switch_pro = false;
        prefs.controller.calibration.left_deadzone = 0.24;
        prefs.controller.calibration.nintendo_layout = true;
        prefs.controller.calibration.rumble_enabled = false;
        prefs.controller_bindings.insert(620, client::BindingChoice::Workshop(987654));

        let json = serde_json::to_string(&prefs).unwrap();
        let restored: Prefs = serde_json::from_str(&json).unwrap();
        assert_eq!(restored.controller, prefs.controller);
        assert_eq!(restored.controller_bindings, prefs.controller_bindings);
    }

    #[test]
    fn steam_profile_ui_defaults_to_classic_and_roundtrips() {
        let legacy: Prefs = serde_json::from_str("{}").unwrap();
        assert!(!legacy.steam_profile_ui);
        assert!(!Prefs::default().steam_profile_ui);

        let prefs = Prefs { steam_profile_ui: true, ..Prefs::default() };
        let json = serde_json::to_string(&prefs).unwrap();
        assert!(serde_json::from_str::<Prefs>(&json).unwrap().steam_profile_ui);
    }

    #[test]
    fn prefs_keep_the_keys_of_the_overlay() {
        use crate::overlay_keys::{Chord, OverlayKeys};
        let legacy: Prefs = serde_json::from_str("{}").unwrap();
        assert_eq!(legacy.overlay_keys, OverlayKeys::default());
        let own = OverlayKeys { overlay: Chord { mods: client::ingame::wire::MOD_CTRL, vk: 0x4F }, ..Default::default() };
        let json = serde_json::to_string(&Prefs { overlay_keys: own, ..Prefs::default() }).unwrap();
        assert_eq!(serde_json::from_str::<Prefs>(&json).unwrap().overlay_keys, own);
    }

    #[test]
    fn prefs_show_whats_new_defaults_true_and_roundtrips() {
        let legacy: Prefs = serde_json::from_str("{}").unwrap();
        assert!(legacy.show_whats_new);
        assert!(Prefs::default().show_whats_new);

        let mut prefs = Prefs::default();
        prefs.show_whats_new = false;
        let json = serde_json::to_string(&prefs).unwrap();
        let restored: Prefs = serde_json::from_str(&json).unwrap();
        assert!(!restored.show_whats_new);
    }

    #[test]
    fn prefs_small_mode_defaults_false_and_roundtrips() {
        let legacy: Prefs = serde_json::from_str("{}").unwrap();
        assert!(!legacy.small_mode);
        assert!(!Prefs::default().small_mode);

        let mut prefs = Prefs::default();
        prefs.small_mode = true;
        let json = serde_json::to_string(&prefs).unwrap();
        let restored: Prefs = serde_json::from_str(&json).unwrap();
        assert!(restored.small_mode);
    }
}

#[cfg(test)]
mod memory_trim_tests {
    use super::finish_memory_trim;

    #[test]
    fn trim_is_due_only_after_a_completed_frame() {
        let ctx = egui::Context::default();
        let mut pending_memory_trim = 0;
        assert!(!finish_memory_trim(&ctx, &mut pending_memory_trim));

        let output = ctx.run_ui(egui::RawInput::default(), |ui| {
            crate::chrome::minimize(ui.ctx());
            assert_eq!(pending_memory_trim, 0);
        });
        output.drop_without_applying_deltas();
        assert!(finish_memory_trim(&ctx, &mut pending_memory_trim));
        assert!(!finish_memory_trim(&ctx, &mut pending_memory_trim));

        // Hide-to-tray queues the countdown directly on the app.
        pending_memory_trim = 1;
        assert!(finish_memory_trim(&ctx, &mut pending_memory_trim));
        assert!(!finish_memory_trim(&ctx, &mut pending_memory_trim));
    }
}
