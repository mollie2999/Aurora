//! `steam://` links, single-instance forwarding, and desktop shortcuts.
//!
//! - Aurora can register itself as the handler for `steam://` links
//!   (Settings → Interface). The previous handler is saved so it can be
//!   restored with one click.
//! - Only one copy runs, the one that holds the lock: a second launch (e.g.
//!   from a link or shortcut) forwards its link to the running window over
//!   localhost and exits. The lock belongs to the settings folder, so two
//!   people on one computer each have their own copy.

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::time::Duration;
use std::sync::{Mutex, mpsc};
use model::parental::Feature;

/// Where a copy listens as long as nobody else on this computer has the port.
/// An older Aurora knows no other.
const PORT: u16 = 47_630;

/// Validate an external web URL, allowing only `https://` and `http://` URLs
/// with a non-empty host and no Windows backslash/UNC authority tricks.
pub fn validate_http_url(raw: &str) -> Option<reqwest::Url> {
    let s = raw.trim();
    if s.chars().any(|c| c.is_control()) {
        return None;
    }
    let rest = if s.get(..8).is_some_and(|p| p.eq_ignore_ascii_case("https://")) {
        &s[8..]
    } else if s.get(..7).is_some_and(|p| p.eq_ignore_ascii_case("http://")) {
        &s[7..]
    } else {
        return None;
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty() || authority.contains('\\') {
        return None;
    }
    let parsed = reqwest::Url::parse(s).ok()?;
    if !matches!(parsed.scheme(), "https" | "http") {
        return None;
    }
    if parsed.host_str().is_none_or(|h| h.is_empty()) {
        return None;
    }
    Some(parsed)
}

/// The session that shows Steam's own pages in Aurora, while it is online and
/// the setting allows it.
static WEB_WINDOW: Mutex<Option<client::Client>> = Mutex::new(None);

/// For tests that change what is static here: one of them at a time.
#[cfg(test)]
pub static WINDOW_IN_TESTS: Mutex<()> = Mutex::new(());

/// From now on [`open_http`] gives Steam's pages to this session, or to the browser.
pub fn use_web_window(client: Option<&client::Client>) {
    *WEB_WINDOW.lock().unwrap() = client.cloned();
}

/// Whether the Steam interface is on, which has more pages of its own.
static STEAM_PAGES: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn use_steam_pages(on: bool) {
    STEAM_PAGES.store(on, std::sync::atomic::Ordering::Relaxed);
}

pub fn steam_pages() -> bool {
    STEAM_PAGES.load(std::sync::atomic::Ordering::Relaxed)
}

/// The limits of the signed-in account, if it has any, and the account.
static LIMITS: std::sync::Mutex<Option<(model::parental::Parental, model::SteamId)>> = std::sync::Mutex::new(None);
/// The last address that they kept closed, and the part that has to be opened for it.
static REFUSED: std::sync::Mutex<Option<(Feature, String)>> = std::sync::Mutex::new(None);

pub fn limit(limits: Option<(model::parental::Parental, model::SteamId)>) {
    *LIMITS.lock().unwrap() = limits;
}

/// An address that was to open and is closed: the player is told.
pub fn take_refused() -> Option<(Feature, String)> {
    REFUSED.lock().unwrap().take()
}

/// Such an address waits for that.
pub fn has_refused() -> bool {
    REFUSED.lock().unwrap().is_some()
}

/// The part of Steam that an address belongs to. One's own profile is known by its chosen name too.
pub(crate) fn part_of(url: &str, me: model::SteamId) -> Option<Feature> {
    client::parental::feature_of_url(by_number(url).as_deref().unwrap_or(url), me)
}

/// The names that people have chosen for the addresses of their profiles, and
/// whose they are, as far as Steam has told.
static NAMES: Mutex<BTreeMap<String, model::SteamId>> = Mutex::new(BTreeMap::new());

pub(crate) fn learn_name(name: &str, id: model::SteamId) {
    NAMES.lock().unwrap().insert(name.to_ascii_lowercase(), id);
}

/// The website has led from `asked` to `url`. From the number of a profile it
/// goes to the chosen name.
pub(crate) fn led(asked: &str, url: &str) {
    let number = asked.strip_prefix("https://steamcommunity.com/profiles/").and_then(|rest| rest.split(['/', '?', '#']).next()?.parse().ok());
    if let (Some(id), Some(name)) = (number, chosen_name(url)) {
        learn_name(&name, id);
    }
}

/// The name that somebody has chosen for the address of their profile, in small letters.
pub(crate) fn chosen_name(url: &str) -> Option<String> {
    let url = validate_http_url(url).filter(is_community)?;
    let name = url.path().strip_prefix("/id/")?.split('/').next()?;
    (!name.is_empty()).then(|| name.to_ascii_lowercase())
}

/// The same address with the number of the profile in place of the chosen name,
/// if it is known whose that is.
pub(crate) fn by_number(url: &str) -> Option<String> {
    let id = *NAMES.lock().unwrap().get(&chosen_name(url)?)?;
    let mut url = validate_http_url(url)?;
    let more = url.path().splitn(4, '/').nth(3).unwrap_or_default().to_owned();
    url.set_path(&format!("/profiles/{id}/{more}"));
    Some(url.into())
}

fn is_community(url: &reqwest::Url) -> bool {
    matches!(url.host_str(), Some("steamcommunity.com" | "www.steamcommunity.com"))
}

/// The closed part that `url` needs. In the browser of the desktop every page also
/// needs the web browser: from there any site can be reached.
fn closed_part((limits, me): &(model::parental::Parental, model::SteamId), url: &str, in_browser: bool) -> Option<Feature> {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let parts = [part_of(url, *me), in_browser.then_some(Feature::Browser)];
    parts.into_iter().flatten().find(|part| limits.blocks(*part, now).is_some())
}

fn refused(url: &str, in_browser: bool) -> bool {
    let Some(part) = LIMITS.lock().unwrap().as_ref().and_then(|limits| closed_part(limits, url, in_browser)) else { return false };
    *REFUSED.lock().unwrap() = Some((part, url.into()));
    true
}

/// Where the store, the community and the other pages of Steam's website open.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum WebPages {
    /// Aurora's own page where it has one, and Steam's in the main window for the rest.
    #[default]
    Own,
    /// Steam's page in the main window, also where Aurora has its own.
    Steam,
    /// Aurora's own pages, and a second window for the rest.
    Window,
    /// Aurora's own pages, and the browser for the rest.
    Browser,
}

/// What [`place`] goes by, besides the address.
#[derive(Clone, Copy, Debug, Default)]
pub struct Web {
    pub choice: WebPages,
    /// The main window can show pages of the website: it has the Steam interface,
    /// and neither Big Picture nor the overlay is in front of it.
    pub main: bool,
    /// The account, whose own pages have Steam's address too.
    pub me: model::SteamId,
}

static WEB: Mutex<Web> = Mutex::new(Web { choice: WebPages::Own, main: false, me: 0 });

pub fn use_web(web: Web) {
    *WEB.lock().unwrap() = web;
}

fn web() -> Web {
    *WEB.lock().unwrap()
}

/// Where an address leads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Place {
    /// Aurora's own page, with its argument.
    Own(String, Option<String>),
    /// The page of Steam's website, in the main window.
    Main,
    /// The page of Steam's website, in the second window.
    Window,
    Browser,
}

/// Where a page of Steam's website goes, when it is the website that is wanted.
/// `online`: Aurora can show such pages at all. What is paid never starts in the
/// main window: its pages end when they are left, and a payment must not.
fn website(url: &reqwest::Url, web: Web, online: bool) -> Place {
    if !online || !client::web_window::is_steam_page(url) || web.choice == WebPages::Browser {
        Place::Browser
    } else if !web.main || web.choice == WebPages::Window || client::web_window::is_payment(url) {
        Place::Window
    } else {
        Place::Main
    }
}

fn place_with(url: &str, web: Web, online: bool) -> Option<Place> {
    let steams = validate_http_url(url).map(|url| website(&url, web, online));
    if web.choice == WebPages::Steam && steams == Some(Place::Main) {
        return steams;
    }
    in_app(url).map(|(page, arg)| Place::Own(page, arg)).or(steams)
}

/// Where a link to `url` leads. `None`: not an address of the web, nor a
/// `steam://` link to a page.
pub fn place(url: &str) -> Option<Place> {
    place_with(url, web(), in_window())
}

/// The page of Steam's website that takes the place of this one of Aurora, for
/// people who have chosen Steam's pages. Not when the argument does something
/// or names something that only Aurora's page can show.
pub fn instead(page: &str, arg: Option<&str>) -> Option<String> {
    instead_with(page, arg, web(), in_window())
}

fn instead_with(page: &str, arg: Option<&str>, web: Web, online: bool) -> Option<String> {
    if web.choice != WebPages::Steam || page == crate::steam::web_page::PAGE || retained_page_arg(page, arg) != arg {
        return None;
    }
    let only_here = match (page, arg.unwrap_or_default()) {
        // A chat, or the link of a friend.
        ("community", arg) => !matches!(arg, "" | "friends" | "invites" | "players" | "add"),
        ("support", arg) => arg.starts_with("ticket:"),
        // Steam's client keeps one's own achievements in the library.
        ("achievements", arg) => !arg.contains('/'),
        // Steam has no address for a place in the queue.
        ("store", arg) => arg.starts_with("discovery/"),
        _ => false,
    };
    let url = crate::steam::shell::address(page, arg, web.me).filter(|_| !only_here)?;
    let steams = website(&validate_http_url(&url)?, web, online);
    (steams == Place::Main).then_some(url)
}

/// Steps to pages in the main window, until the app comes to them.
static ASKED: Mutex<Vec<extensions::Action>> = Mutex::new(Vec::new());

fn ask(page: String, arg: Option<String>) {
    ASKED.lock().unwrap().push(extensions::Action::Navigate { page, arg });
}

/// The steps that [`open_http`] and [`open_link`] have kept for the main window.
pub(crate) fn take_pages() -> Vec<extensions::Action> {
    std::mem::take(&mut *ASKED.lock().unwrap())
}

/// Open an `https://` or `http://` URL: a page of Steam in Aurora, as chosen in
/// the settings, anything else in the user's browser. It is always Steam's page,
/// also where Aurora has its own; a link to either goes through [`web_action`].
pub fn open_http(url: &str) -> bool {
    let Some(mut parsed) = validate_http_url(url) else { return false };
    if refused(url, false) {
        return true;
    }
    match website(&parsed, web(), in_window()) {
        Place::Main => {
            let _ = parsed.set_scheme("https");
            ask(crate::steam::web_page::PAGE.into(), Some(parsed.into()));
            true
        }
        Place::Window => open_in_window(url),
        _ => open_in_browser(url),
    }
}

/// Open a page of Steam in the second window, which leaves the main one as it
/// is. Anything else goes to the user's browser.
pub fn open_in_window(url: &str) -> bool {
    let Some(mut parsed) = validate_http_url(url) else { return false };
    if refused(url, false) {
        return true;
    }
    if client::web_window::is_steam_page(&parsed)
        && let Some(client) = &*WEB_WINDOW.lock().unwrap()
    {
        let _ = parsed.set_scheme("https");
        client.send(client::Command::OpenWebPage(web_page(parsed)));
        return true;
    }
    open_in_browser(url)
}

/// What a page of Steam's website needs to be shown by Aurora.
pub fn web_page(url: reqwest::Url) -> client::web_window::WebPage {
    // The session compares it with the limits, and knows one's own profile by its number only.
    let limited = LIMITS.lock().unwrap().is_some();
    let url = by_number(url.as_str()).filter(|_| limited).unwrap_or_else(|| url.into());
    let language = i18n::language();
    let words = ["Back", "Forward", "Reload", "Copied!", "Not secure", "Minimize", "Maximize", "Close", "This site did not show a valid certificate, so the page was not loaded.", "This page stopped working", "Reload it to try again.", "Another site:", "{site} was not opened. In a payment Aurora opens https pages only, no files and no other programs. If the payment can't go on, your cart has a link to pay in the browser instead."].map(i18n::tr);
    client::web_window::WebPage { url, language: language.steam_name(), code: language.code(), words: words.join("\t") }
}

/// Open an external `https://` or `http://` URL in the user's browser.
pub fn open_in_browser(url: &str) -> bool {
    let Some(parsed) = validate_http_url(url) else { return false };
    if refused(url, true) {
        return true;
    }
    open::that_detached(parsed.as_str()).is_ok()
}

/// Whether pages of Steam's website open in Aurora now, and a payment in its second window.
pub fn in_window() -> bool {
    WEB_WINDOW.lock().unwrap().is_some()
}

/// The hint of a button that opens a page of Steam's website.
pub fn where_it_opens() -> &'static str {
    where_opens("https://steamcommunity.com/")
}

/// The hint of a button that opens this page of Steam's website.
pub fn where_opens(url: &str) -> &'static str {
    opens_elsewhere(url).unwrap_or(i18n::t!("Opens Steam's page"))
}

/// [`where_opens`] when that is not the main window.
pub fn opens_elsewhere(url: &str) -> Option<&'static str> {
    match validate_http_url(url).map(|url| website(&url, web(), in_window())) {
        Some(Place::Main) => None,
        Some(Place::Window) => Some(i18n::t!("Opens in a window of Aurora")),
        _ => Some(i18n::t!("Opens in your browser")),
    }
}

/// The web page of a player's profile, from a Steam ID a game gave us.
pub(crate) fn profile_url(steam_id: &str) -> Option<String> {
    let id = steam_id.parse::<u64>().ok()?;
    // Only players have a profile page, not lobbies, groups or servers.
    let player = id >> 52 == 0x11 && id as u32 != 0;
    player.then(|| format!("https://steamcommunity.com/profiles/{id}"))
}

/// The page in Aurora a Steam web link stands for, if Aurora has one:
/// profiles (`/profiles/<id>` and custom `/id/<name>` URLs), store pages,
/// and the community pages the hub shows (workshop, guides, discussions…).
pub fn in_app(url: &str) -> Option<(String, Option<String>)> {
    let numbered = by_number(url);
    let url = numbered.as_deref().unwrap_or(url).trim();
    if let Some(rest) = url.trim_matches('"').strip_prefix("steam://") {
        let (command, target) = rest.split_once('/')?;
        if command.eq_ignore_ascii_case("url") {
            let (destination, id) = target.trim_end_matches('/').split_once('/')?;
            if destination.eq_ignore_ascii_case("SteamIDPage") {
                let id = id.parse::<u64>().ok().filter(|&id| id != 0)?;
                return Some(("profile".into(), Some(id.to_string())));
            }
        }
        if command.eq_ignore_ascii_case("openurl") && validate_http_url(target).is_some() {
            return in_app(target);
        }
        return None;
    }
    let scheme_len = if url.get(..8).is_some_and(|p| p.eq_ignore_ascii_case("https://")) {
        8
    } else if url.get(..7).is_some_and(|p| p.eq_ignore_ascii_case("http://")) {
        7
    } else {
        return None;
    };
    let rest = &url[scheme_len..];
    let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
    let host = host.to_ascii_lowercase();
    let host = host.strip_prefix("www.").unwrap_or(&host);
    let parts: Vec<&str> = path.split(['?', '#']).next().unwrap_or_default().split('/').filter(|p| !p.is_empty()).collect();
    let me = web().me;
    let page = |page: &str, arg: Option<&str>| Some((page.to_string(), arg.map(String::from)));
    let own = match (host, parts.as_slice()) {
        // The profile of the account that is signed in.
        ("steamcommunity.com", [my, ..]) if my.eq_ignore_ascii_case("my") && me != 0 => {
            return in_app(&format!("https://steamcommunity.com/profiles/{me}{}", &path.trim_start_matches('/')[2..]));
        }
        ("steamcommunity.com", [kind, who, more @ ..]) if kind.eq_ignore_ascii_case("id") => in_profile(&format!("id:{who}"), false, more, path),
        ("steamcommunity.com", [kind, who, more @ ..]) if kind.eq_ignore_ascii_case("profiles") => {
            let id = who.parse::<u64>().ok()?;
            in_profile(&id.to_string(), id == me && me != 0, more, path)
        }
        ("steamcommunity.com", []) if !path.contains("subsection=") => page(crate::builtin::community_home::PAGE, None),
        ("steamcommunity.com", []) if path.contains("subsection=broadcasts") => page(crate::builtin::community_home::PAGE, Some("broadcasts")),
        ("steamcommunity.com", ["broadcast", "watch", id]) => page(crate::builtin::community_home::PAGE, Some(&format!("watch:{}", id.parse::<u64>().ok()?))),
        // A link that invites a friend, or the short address of a profile.
        ("s.team", ["p", ..]) => {
            return match client::friends_add::who(url)? {
                client::friends_add::Who::Invite(..) => Some(("community".into(), Some(format!("add:{url}")))),
                client::friends_add::Who::Player(id) => Some(("profile".into(), Some(id.to_string()))),
                client::friends_add::Who::Named(_) => None,
            };
        }
        ("store.steampowered.com", [app, id, ..]) if app.eq_ignore_ascii_case("app") => {
            return Some(("store".into(), Some(format!("app:{}", id.parse::<u64>().ok()?))));
        }
        ("store.steampowered.com", _) => crate::builtin::store::arg_of_url(&validate_http_url(url)?, me).map(|arg| ("store".into(), arg)),
        // Alone or with a language, such as "fr" or "zh-cn".
        ("help.steampowered.com", [language @ .., "wizard", "HelpWithGame"]) if language.len() <= 1 => {
            let game = validate_http_url(url)?.query_pairs().find(|(name, _)| name == "appid")?.1.parse::<model::AppId>().ok()?;
            page("support", Some(&format!("game:{game}")))
        }
        ("help.steampowered.com", [] | [_]) if parts.first().is_none_or(|p| p.len() == 2 || p.as_bytes().get(2) == Some(&b'-')) => page("support", None),
        _ => None,
    };
    own.or_else(|| {
        let (page, arg) = crate::builtin::hub::route(url)?.to_page();
        // One's own achievements have no player in their argument.
        let arg = arg.map(|arg| arg.strip_suffix(&format!("/{me}")).filter(|_| page == "achievements").map_or(arg.clone(), String::from));
        Some((page, arg))
    })
}

/// The page in Aurora for `more`, which stands behind the name in the `path` of
/// a profile. `None`: only Steam has it.
fn in_profile(who: &str, mine: bool, more: &[&str], path: &str) -> Option<(String, Option<String>)> {
    let more: Vec<String> = more.iter().map(|part| part.to_ascii_lowercase()).collect();
    let more: Vec<&str> = more.iter().map(String::as_str).collect();
    let section = |name: &str| Some(("profile".to_string(), Some(format!("{who}{name}"))));
    let page = |page: &str, arg: Option<&str>| Some((page.to_string(), arg.map(String::from)));
    match more[..] {
        [] => section(""),
        ["games"] => section("/games"),
        ["badges"] => section("/badges"),
        ["recommended" | "reviews"] => section("/reviews"),
        ["groups"] => section("/groups"),
        ["groupscommon"] => section("/groupscommon"),
        ["gamecards", _] if let Some((app, foil)) = crate::builtin::profile::card_set_of(path) => section(&format!("/cards/{app}{}", if foil { "/foil" } else { "" })),
        ["home"] if mine => page(crate::builtin::community_home::PAGE, Some("friends")),
        ["friends"] if mine => page("community", None),
        ["friends", "pending"] if mine => page("community", Some("invites")),
        ["friends", "coplay"] if mine => page("community", Some("players")),
        ["friends", "add"] if mine => page("community", Some("add")),
        ["edit"] if mine => page("profile", Some("edit")),
        ["edit", part] if mine => page("profile", Some(&format!("edit/{part}"))),
        _ => None,
    }
}

/// A button that leads to a page of Steam, with a hint when Aurora has no such
/// page of its own.
pub fn hint(button: egui::Response, url: &str) -> egui::Response {
    if in_app(url).is_some() { button } else { button.on_hover_text(where_opens(url)) }
}

/// Where a link clicked in Steam text goes: a page in Aurora when it has one
/// and Steam's was not chosen in its place, otherwise its page on the web.
pub fn web_action(url: &str) -> Option<extensions::Action> {
    if let Some(Place::Own(page, arg)) = place(url) {
        return Some(extensions::Action::Navigate { page, arg });
    }
    open_http(url);
    None
}

/// [`web_action`] for a place that cannot ask for a step by itself.
pub fn open_link(url: &str) {
    match place(url) {
        Some(Place::Own(page, arg)) if web().main => ask(page, arg),
        _ => _ = open_http(url),
    }
}

/// Right-clicking empty space on a page offers "Copy page URL" (its address
/// on Steam), like a browser. Call it before drawing the page: its widgets
/// are added after, so they keep their own clicks and menus. The Steam
/// interface shows the same address over the page.
pub fn page_url_menu(ui: &mut egui::Ui, url: &str) {
    ui.data_mut(|d| d.insert_temp(page_url_id(), url.to_string()));
    let resp = ui.interact(ui.max_rect(), ui.scope_id().with("aurora-page-url-menu"), egui::Sense::click());
    resp.context_menu(|ui| {
        if ui.button(format!("{}  {}", ui::icons::COPY, i18n::t!("Copy page URL"))).clicked() {
            ui.ctx().copy_text(url.to_string());
            ui.close();
        }
    });
}

fn page_url_id() -> egui::Id {
    egui::Id::unique("aurora-page-url")
}

/// The address that a page gave to [`page_url_menu`] since the last call.
pub fn take_page_url(ctx: &egui::Context) -> Option<String> {
    ctx.data_mut(|d| d.remove_temp(page_url_id()))
}

/// `base` with these query parameters, encoded.
pub fn with_query(base: &str, params: &[(&str, &str)]) -> String {
    reqwest::Url::parse_with_params(base, params).map(String::from).unwrap_or_else(|_| base.to_string())
}

/// Whether Aurora can open this Steam destination.
pub(crate) fn is_aurora_link(url: &str) -> bool {
    in_app(url).is_some() || parse(url).is_some_and(|link| !matches!(link, Link::Show | Link::Unsupported)) || big_picture_mode(url).is_some()
}

/// Makes steps to pages of Aurora out of the links in this window that the frame
/// asks the browser to open, where Aurora has such a page. Call it after the
/// window is drawn. True if there were any.
pub(crate) fn follow(ctx: &egui::Context, actions: &mut Vec<extensions::Action>) -> bool {
    let before = actions.len();
    ctx.output_mut(|out| {
        out.commands.retain(|command| {
            let page = if let egui::OutputCommand::OpenUrl(url) = command { in_app(&url.url) } else { None };
            page.map(|(page, arg)| actions.push(extensions::Action::Navigate { page, arg })).is_none()
        });
    });
    actions.len() > before
}

/// Keep the destination of a Steam link without re-running its command.
pub(crate) fn retained_page_arg<'a>(page: &str, arg: Option<&'a str>) -> Option<&'a str> {
    let arg = arg?;
    match (page, arg.split_once(':')) {
        // A collection. Everything else with a colon does something to a game.
        ("library", Some(("col" | "col-name", _))) => Some(arg),
        ("library", Some(("friend", _))) => None,
        ("library", Some((_, id))) => Some(id),
        ("servers", Some(("connect", _))) => None,
        (crate::builtin::community_home::PAGE, Some(("watch", _))) => None,
        ("library", _) if matches!(arg, "restore" | "add") => None,
        _ => Some(arg),
    }
}

/// Validate a YouTube video ID (`[A-Za-z0-9_-]+`).
pub fn valid_youtube_id(id: &str) -> Option<&str> {
    let id = id.trim();
    (!id.is_empty() && id.len() <= 64 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')).then_some(id)
}

/// Open a validated YouTube video ID on `youtube.com`.
pub fn open_youtube(id: &str) -> bool {
    let Some(id) = valid_youtube_id(id) else { return false };
    open_http(&format!("https://www.youtube.com/watch?v={id}"))
}

/// What a `steam://` link asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Link {
    Run(u32),
    Install(u32),
    Uninstall(u32),
    Validate(u32),
    CdKeys(u32),
    Store(u32),
    Connect { addr: String, password: Option<String> },
    /// The broadcast of somebody.
    Watch(u64),
    Page(&'static str),
    /// What Steam recorded of a game.
    Recording(u32),
    /// The friends list: a window in the Steam interface, a page elsewhere.
    Friends,
    /// A page of Steam's website.
    Web(String),
    Show,
    /// A command Aurora doesn't have, or one with a target it can't read.
    Unsupported,
}

/// `host:port`; without a port, the one Source games listen on, like Steam.
fn valid_connect_addr(raw: &str) -> Option<String> {
    let addr = raw.trim();
    if addr.is_empty()
        || addr.len() > 253
        || addr.chars().any(|c| c.is_whitespace() || c.is_control() || matches!(c, ';' | '"' | '\'' | '\\' | '/'))
    {
        return None;
    }
    let addr = if addr.contains(':') && !addr.ends_with(']') { addr.to_string() } else { format!("{addr}:27015") };
    let (host, port) = addr.rsplit_once(':')?;
    if host.is_empty() {
        return None;
    }
    let port_num: u16 = port.parse().ok()?;
    if port_num == 0 {
        return None;
    }
    if host.starts_with('[') && host.ends_with(']') {
        let inner = &host[1..host.len() - 1];
        inner.parse::<std::net::Ipv6Addr>().ok()?;
    } else if host.parse::<std::net::Ipv4Addr>().is_err() {
        if !host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.'))
            || host.starts_with('.')
            || host.ends_with('.')
        {
            return None;
        }
    }
    Some(addr)
}

fn valid_connect_password(raw: Option<&str>) -> Option<String> {
    let p = raw?.trim();
    if p.is_empty() || p.len() > 128 || p.chars().any(|c| c.is_control() || matches!(c, ';' | '"' | '\n' | '\r')) {
        return None;
    }
    Some(p.to_string())
}

/// What a link asks for. `None` when it isn't a `steam://` link.
pub fn parse(url: &str) -> Option<Link> {
    let command = url.trim().trim_matches('"').strip_prefix("steam://")?;
    Some(parse_command(command.trim_end_matches('/')).unwrap_or(Link::Unsupported))
}

fn parse_command(command: &str) -> Option<Link> {
    let mut parts = command.split('/');
    let verb = parts.next()?.to_lowercase();
    let id = || parts.clone().next().and_then(|p| p.parse::<u32>().ok());
    Some(match verb.as_str() {
        "rungameid" | "run" | "launch" => Link::Run(id()?),
        "install" => Link::Install(id()?),
        "uninstall" => Link::Uninstall(id()?),
        "validate" => Link::Validate(id()?),
        "cdkeys" => Link::CdKeys(id()?),
        "store" | "advertise" => Link::Store(id()?),
        "connect" => Link::Connect {
            addr: valid_connect_addr(parts.next()?)?,
            password: valid_connect_password(parts.next()),
        },
        "broadcast" if parts.next() == Some("watch") => Link::Watch(parts.next()?.parse().ok()?),
        "nav" | "open" => match parts.next().unwrap_or_default() {
            "downloads" => Link::Page("downloads"),
            "friends" => Link::Friends,
            "settings" => Link::Page("settings"),
            "games" | "library" => Link::Page("library"),
            "servers" => Link::Page("servers"),
            "screenshots" | "media" => Link::Page("screenshots"),
            "recording" => Link::Recording(parts.next()?.parse().ok()?),
            "" | "main" => Link::Show,
            _ => return None,
        },
        "friends" => Link::Friends,
        "openurl" => {
            let url = validate_http_url(command.split_once('/')?.1)?;
            Link::Web(client::web_window::is_steam_page(&url).then(|| url.into())?)
        }
        "" => Link::Show,
        _ => return None,
    })
}

const LISTEN_TIMEOUT: Duration = Duration::from_millis(500);
const FORWARD_TIMEOUT: Duration = Duration::from_secs(2);
const MAX_LINE_BYTES: u64 = 2048;

const TOKEN_FILE: &str = "links.token";
/// The token again, and the port that belongs to it.
const PORT_FILE: &str = "links.port";

fn generate_token() -> String {
    client::ipc::os_random_hex(32)
}

fn ensure_private_dir(dir: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
        let mut b = std::fs::DirBuilder::new();
        b.recursive(true).mode(0o700);
        b.create(dir)?;
        let meta = std::fs::symlink_metadata(dir)?;
        if meta.file_type().is_symlink() {
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "config dir is a symlink"));
        }
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
        Ok(())
    }
    #[cfg(not(unix))]
    {
        std::fs::create_dir_all(dir)
    }
}

fn write_token_file(path: &Path, token: &str) -> std::io::Result<()> {
    let Some(dir) = path.parent() else {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "missing token parent dir"));
    };
    ensure_private_dir(dir)?;
    if let Ok(meta) = std::fs::symlink_metadata(path) {
        if meta.file_type().is_symlink() {
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "token path is a symlink"));
        }
    }
    let tmp = dir.join(format!(".links-token-{}-{}.tmp", std::process::id(), &generate_token()[..16]));
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let write_res = (|| -> std::io::Result<()> {
        let mut f = opts.open(&tmp)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            f.set_permissions(std::fs::Permissions::from_mode(0o600))?;
        }
        f.write_all(token.as_bytes())?;
        f.sync_all()?;
        Ok(())
    })();
    if let Err(e) = write_res {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    if let Err(e) = std::fs::rename(&tmp, path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    Ok(())
}

fn read_private_file(path: &Path) -> Option<String> {
    let meta = std::fs::symlink_metadata(path).ok()?;
    if !meta.is_file() || meta.file_type().is_symlink() {
        return None;
    }
    std::fs::read_to_string(path).ok()
}

fn read_token_file(path: &Path) -> Option<String> {
    let tok = read_private_file(path)?;
    let tok = tok.trim();
    (tok.len() >= 32 && tok.bytes().all(|b| b.is_ascii_hexdigit())).then(|| tok.to_string())
}

/// The port of the copy that wrote the token in `dir`. `None`: an older Aurora
/// wrote it, which listens on [`PORT`] and leaves the file of a later one as it is.
fn read_port(dir: &Path) -> Option<u16> {
    let file = read_private_file(&dir.join(PORT_FILE))?;
    let (token, port) = file.trim().split_once(' ')?;
    (read_token_file(&dir.join(TOKEN_FILE))? == token).then(|| port.parse().ok())?
}

fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b.iter()).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// Sent by a second start that shows no window (`--tray`), and by any other one
/// to see whether the running copy answers: nothing to do.
pub(crate) const STAY_HIDDEN: &str = "tray";
pub(crate) const BIG_PICTURE: &str = "bigpicture";
pub(crate) const BIG_PICTURE_WINDOW: &str = "bigpicture-window";
pub(crate) const DECK_PREVIEW: &str = "deck-preview";
pub(crate) const DECK_PREVIEW_WINDOW: &str = "deck-preview-window";

pub(crate) fn big_picture_request(args: impl IntoIterator<Item = impl AsRef<str>>) -> Option<&'static str> {
    let (mut deck, mut window, mut fullscreen) = (false, false, false);
    for arg in args {
        match arg.as_ref() {
            "--steam-deck" => deck = true,
            "--steam-deck=window" => {
                deck = true;
                window = true;
            }
            "--bigpicture=window" => window = true,
            "--bigpicture" => fullscreen = true,
            _ => {}
        }
    }
    match (deck, window, fullscreen) {
        (true, true, _) => Some(DECK_PREVIEW_WINDOW),
        (true, false, _) => Some(DECK_PREVIEW),
        (false, true, _) => Some(BIG_PICTURE_WINDOW),
        (false, false, true) => Some(BIG_PICTURE),
        _ => None,
    }
}

pub(crate) fn big_picture_mode(request: &str) -> Option<(bool, bool)> {
    match request {
        BIG_PICTURE => Some((false, false)),
        BIG_PICTURE_WINDOW => Some((false, true)),
        DECK_PREVIEW => Some((true, false)),
        DECK_PREVIEW_WINDOW => Some((true, true)),
        _ => None,
    }
}

/// True when `--desktop` was passed on the command line to opt out of automatic
/// Steam Deck Big Picture startup.
pub(crate) fn desktop_requested(args: impl IntoIterator<Item = impl AsRef<str>>) -> bool {
    args.into_iter().any(|a| a.as_ref() == "--desktop")
}


pub(crate) fn is_allowed_payload(payload: &str) -> bool {
    let p = payload.trim();
    matches!(p, "show" | STAY_HIDDEN) || big_picture_mode(p).is_some() || parse(p).is_some()
}

pub struct LinkRequest {
    pub arg: String,
    pub activation_token: Option<String>,
}

fn valid_activation_token(token: &str) -> bool {
    !token.is_empty() && !token.chars().any(char::is_control)
}

fn parse_request(payload: &str) -> Option<LinkRequest> {
    let (arg, activation_token) = if let Some(encoded) = payload.strip_prefix("activate ") {
        let (arg, token): (String, String) = serde_json::from_str(encoded).ok()?;
        if !valid_activation_token(&token) {
            return None;
        }
        (arg, Some(token))
    } else {
        (payload.to_owned(), None)
    };
    let arg = arg.trim();
    (!arg.contains(['\r', '\n']) && is_allowed_payload(arg)).then(|| LinkRequest { arg: arg.to_owned(), activation_token })
}

/// Take one request and pass it on. Returns whether it got through.
fn accept_one(mut stream: TcpStream, expected_token: &str, tx: &mpsc::Sender<LinkRequest>) -> Option<()> {
    if !stream.peer_addr().is_ok_and(|a| a.ip().is_loopback()) {
        return None;
    }
    stream.set_read_timeout(Some(LISTEN_TIMEOUT)).ok()?;
    stream.set_write_timeout(Some(LISTEN_TIMEOUT)).ok()?;
    let mut line = String::new();
    BufReader::new((&stream).take(MAX_LINE_BYTES)).read_line(&mut line).ok()?;
    if !line.ends_with('\n') {
        return None;
    }
    let trimmed = line.trim_end_matches(['\r', '\n']);
    let (got_token, payload) = trimmed.split_once(' ')?;
    if expected_token.is_empty() || !ct_eq(got_token.as_bytes(), expected_token.as_bytes()) {
        return None;
    }
    // Nobody receives: this copy is closing. Without an answer the later one
    // waits for the lock and takes its place.
    tx.send(parse_request(payload.trim())?).ok()?;
    let _ = stream.write_all(b"ok\n").and_then(|_| stream.flush());
    Some(())
}

/// Whether the running copy took the line. After a time-out it hasn't said so
/// yet: the line is in its socket, and it reads it later.
fn forward_line(addr: SocketAddr, line: &str) -> std::io::Result<bool> {
    let mut stream = TcpStream::connect_timeout(&addr, FORWARD_TIMEOUT).map_err(|e| std::io::Error::new(std::io::ErrorKind::NotConnected, e))?;
    stream.set_read_timeout(Some(FORWARD_TIMEOUT))?;
    stream.set_write_timeout(Some(FORWARD_TIMEOUT))?;
    stream.write_all(line.as_bytes())?;
    stream.flush()?;
    let mut ack = String::new();
    match BufReader::new(stream.take(16)).read_line(&mut ack)? {
        0 => Ok(false),
        _ if ack.trim() == "ok" => Ok(true),
        _ => Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "invalid link acknowledgement")),
    }
}

fn forward_with(addr: SocketAddr, token_file: &Path, arg: &str, activation_token: Option<&str>) -> std::io::Result<bool> {
    let Some(token) = read_token_file(token_file) else { return Ok(false) };
    let fits = |arg: &str| (token.len() + arg.len() + 2) as u64 <= MAX_LINE_BYTES;
    // What the running copy wouldn't take brings up its window: starting a
    // second Aurora on the same settings is worse than losing the link.
    let arg = Some(arg.trim()).filter(|arg| fits(arg) && !arg.contains(['\r', '\n']) && is_allowed_payload(arg)).unwrap_or("show");
    if let Some(activation_token) = activation_token.filter(|token| valid_activation_token(token))
        && let Ok(encoded) = serde_json::to_string(&(arg, activation_token))
    {
        let line = format!("{token} activate {encoded}\n");
        if line.len() as u64 <= MAX_LINE_BYTES {
            match forward_line(addr, &line) {
                // Older listeners close an unrecognized request without an acknowledgement.
                Ok(false) => {}
                result => return result,
            }
        }
    }
    forward_line(addr, &format!("{token} {arg}\n"))
}

/// Try to hand `arg` to the copy that runs on the settings in `dir`. Returns
/// true if it did.
fn forward_to_running(dir: &Path, arg: &str, activation_token: Option<&str>) -> bool {
    let (port, token_file) = (read_port(dir), dir.join(TOKEN_FILE));
    let send = |arg, activation_token| forward_with(SocketAddr::from(([127, 0, 0, 1], port.unwrap_or(PORT))), &token_file, arg, activation_token);
    if port.is_none() {
        return send(arg, activation_token).unwrap_or(false);
    }
    // A copy that gets no processor time reads every line once it does, and
    // this is tried again and again. So the link goes out only after an answer,
    // and once: a copy that stops right then still has it in its socket.
    send(STAY_HIDDEN, None).unwrap_or(false)
        && send(arg, activation_token).unwrap_or_else(|e| matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut))
}

/// What this launch should do: run as the app (holding the lock that says
/// so), or exit because another copy is running.
pub enum Instance {
    /// No other copy runs. The lock (if it could be made) must be kept
    /// until the app quits.
    Primary(Option<std::fs::File>),
    /// Another copy runs and got the link.
    Exit,
    /// Another copy runs, but takes no link.
    NoAnswer,
}

/// How long a later launch keeps trying to reach a copy that is still
/// starting (its link listener opens a moment after its process starts) or
/// that is closing.
pub(crate) const CLAIM_PATIENCE: Duration = Duration::from_secs(20);

/// Hand `arg` to a running copy, or become the one running copy.
pub fn claim_instance(arg: &str, activation_token: Option<&str>) -> Instance {
    let dir = client::store::config_dir();
    claim(&dir.join("instance.lock"), CLAIM_PATIENCE, || forward_to_running(&dir, arg, activation_token))
}

/// A copy that is still starting holds the lock before it can take links, so
/// a later launch waits for it instead of starting a second app.
fn claim(lock: &Path, patience: Duration, mut forward: impl FnMut() -> bool) -> Instance {
    let started = std::time::Instant::now();
    loop {
        if forward() {
            return Instance::Exit;
        }
        match lock_instance(lock) {
            Ok(file) => return Instance::Primary(Some(file)),
            // Can't make the lock at all: run as before rather than not at all.
            Err(LockError::Unavailable) => return Instance::Primary(None),
            Err(LockError::Held) if started.elapsed() >= patience => {
                eprintln!("Aurora is already running, but it did not answer for {} seconds. End that copy to start a new one.", patience.as_secs());
                return Instance::NoAnswer;
            }
            Err(LockError::Held) => std::thread::sleep(Duration::from_millis(250)),
        }
    }
}

#[derive(Debug, PartialEq)]
enum LockError {
    /// Another copy holds it.
    Held,
    /// The lock file couldn't be opened.
    Unavailable,
}

/// Take the one-running-copy lock: an exclusive lock on a file in the settings
/// folder, released by the system when the process ends (even a crash).
fn lock_instance(path: &Path) -> Result<std::fs::File, LockError> {
    // A folder that the listener refuses gets no lock either: a later launch
    // would wait for an answer that can't come.
    if let Some(dir) = path.parent() {
        ensure_private_dir(dir).map_err(|_| LockError::Unavailable)?;
    }
    let file = std::fs::OpenOptions::new().read(true).write(true).create(true).truncate(false).open(path).map_err(|_| LockError::Unavailable)?;
    match file.try_lock() {
        Ok(()) => Ok(file),
        Err(std::fs::TryLockError::WouldBlock) => Err(LockError::Held),
        Err(std::fs::TryLockError::Error(_)) => Err(LockError::Unavailable),
    }
}

fn serve_listener(listener: TcpListener, token: String, tx: mpsc::Sender<LinkRequest>, ctx: egui::Context) {
    for stream in listener.incoming().flatten() {
        if accept_one(stream, &token, &tx).is_some() {
            ctx.request_repaint_of(egui::ViewportId::ROOT);
        }
    }
}

/// Listen on `port`, or on another one when somebody else on this computer has
/// it, and leave the number and a new token in `dir` for later launches.
fn open_listener(dir: &Path, port: u16) -> std::io::Result<(TcpListener, String)> {
    let listener = TcpListener::bind(("127.0.0.1", port)).or_else(|_| TcpListener::bind(("127.0.0.1", 0)))?;
    let token = generate_token();
    write_token_file(&dir.join(PORT_FILE), &format!("{token} {}", listener.local_addr()?.port()))?;
    write_token_file(&dir.join(TOKEN_FILE), &token)?;
    Ok((listener, token))
}

/// Listen for authenticated links from later launches. Each line received
/// carries `<token> <link|show>` or `<token> activate ["<link|show>","<activation token>"]`.
/// Only the copy that holds the lock may, because the links are for that one.
pub fn listen(ctx: egui::Context) -> mpsc::Receiver<LinkRequest> {
    let (tx, rx) = mpsc::channel();
    match open_listener(&client::store::config_dir(), PORT) {
        Ok((listener, token)) => _ = std::thread::spawn(move || serve_listener(listener, token, tx, ctx)),
        Err(e) => tracing::warn!("links listener disabled: {e}"),
    }
    rx
}

#[cfg(windows)]
fn exe() -> String {
    std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_default()
}

#[cfg(windows)]
fn config_backup() -> PathBuf {
    client::store::config_dir().join("steam-protocol-backup.txt")
}

#[cfg(windows)]
fn reg(args: &[&str]) -> Option<String> {
    use std::os::windows::process::CommandExt;
    let out = std::process::Command::new("reg").args(args).creation_flags(0x0800_0000).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

#[cfg(windows)]
const KEY: &str = r"HKCU\Software\Classes\steam\shell\open\command";

/// The command currently registered for `steam://` links, if any.
#[cfg(windows)]
pub fn current_handler() -> Option<String> {
    let out = reg(&["query", KEY, "/ve"])?;
    let line = out.lines().find(|l| l.contains("REG_SZ"))?;
    Some(line.split("REG_SZ").nth(1)?.trim().to_string())
}

#[cfg(windows)]
pub fn is_default_handler() -> bool {
    current_handler().is_some_and(|h| h.to_lowercase().contains(&exe().to_lowercase()))
}

/// Make Aurora open `steam://` links (saves the old handler first).
#[cfg(windows)]
pub fn register() -> Result<(), String> {
    if let Some(old) = current_handler().filter(|h| !h.to_lowercase().contains(&exe().to_lowercase())) {
        let _ = std::fs::create_dir_all(client::store::config_dir());
        let _ = std::fs::write(config_backup(), old);
    }
    let cmd = format!("\"{}\" \"%1\"", exe());
    let ok = reg(&["add", r"HKCU\Software\Classes\steam", "/ve", "/d", "URL:steam protocol", "/f"]).is_some()
        && reg(&["add", r"HKCU\Software\Classes\steam", "/v", "URL Protocol", "/d", "", "/f"]).is_some()
        && reg(&["add", KEY, "/ve", "/d", &cmd, "/f"]).is_some();
    if ok { Ok(()) } else { Err("Windows refused the change".into()) }
}

/// Give `steam://` links back to whatever handled them before.
#[cfg(windows)]
pub fn unregister() -> Result<(), String> {
    match std::fs::read_to_string(config_backup()) {
        Ok(old) if !old.trim().is_empty() => {
            reg(&["add", KEY, "/ve", "/d", old.trim(), "/f"]).ok_or("Windows refused the change")?;
        }
        _ => {
            // Nothing saved: point back at the official client if it's installed.
            if let Some(root) = local::find_steam_root() {
                let cmd = format!("\"{}\" -- \"%1\"", root.join("steam.exe").display());
                reg(&["add", KEY, "/ve", "/d", &cmd, "/f"]).ok_or("Windows refused the change")?;
            }
        }
    }
    Ok(())
}

#[cfg(target_os = "linux")]
pub use crate::desktop_entry::{is_default_handler, register, unregister};

#[cfg(not(any(windows, target_os = "linux")))]
pub fn is_default_handler() -> bool {
    false
}
#[cfg(not(any(windows, target_os = "linux")))]
pub fn register() -> Result<(), String> {
    Err("Only supported on Windows and Linux for now".into())
}
#[cfg(not(any(windows, target_os = "linux")))]
pub fn unregister() -> Result<(), String> {
    Ok(())
}

/// Put a shortcut to a game on the desktop (an internet shortcut to
/// `steam://rungameid/<id>`, with the game's own icon).
pub fn desktop_shortcut(app_id: u32, name: &str, icon: Option<PathBuf>) -> Result<PathBuf, String> {
    let desktop = directories::UserDirs::new().and_then(|d| d.desktop_dir().map(|p| p.to_path_buf())).ok_or("No desktop folder found")?;
    let safe: String = name
        .chars()
        .map(|c| if c.is_control() || r#"\/:*?"<>|"#.contains(c) { ' ' } else { c })
        .collect();
    let trimmed = safe.trim().trim_matches('.');
    let file_stem = if trimmed.is_empty() { format!("app-{app_id}") } else { trimmed.to_string() };
    let path = desktop.join(format!("{file_stem}.url"));
    let mut text = format!("[InternetShortcut]\r\nURL=steam://rungameid/{app_id}\r\n");
    if let Some(icon) = icon {
        let icon_str = icon.display().to_string();
        if !icon_str.chars().any(char::is_control) {
            text.push_str(&format!("IconFile={icon_str}\r\nIconIndex=0\r\n"));
        }
    }
    std::fs::write(&path, text).map_err(|e| e.to_string())?;
    Ok(path)
}

/// Delete desktop shortcuts that start this game (ours and Steam's both use
/// `steam://rungameid/<id>`). Returns how many were removed.
pub fn remove_desktop_shortcuts(app_id: u32) -> usize {
    let mut dirs = Vec::new();
    if let Some(d) = directories::UserDirs::new().and_then(|d| d.desktop_dir().map(|p| p.to_path_buf())) {
        dirs.push(d);
    }
    if let Some(public) = std::env::var_os("PUBLIC") {
        dirs.push(PathBuf::from(public).join("Desktop"));
    }
    let mut removed = 0;
    for dir in dirs {
        let Ok(entries) = std::fs::read_dir(&dir) else { continue };
        for e in entries.flatten() {
            let path = e.path();
            if path.extension().and_then(|x| x.to_str()).is_none_or(|x| !x.eq_ignore_ascii_case("url")) {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(&path) else { continue };
            if shortcut_runs(&text, app_id) && std::fs::remove_file(&path).is_ok() {
                removed += 1;
            }
        }
    }
    removed
}

/// Whether a .url file's target is exactly this game.
fn shortcut_runs(text: &str, app_id: u32) -> bool {
    text.lines().any(|l| {
        let l = l.trim();
        l.strip_prefix("URL=").is_some_and(|u| {
            let u = u.trim().trim_end_matches('/');
            u == format!("steam://rungameid/{app_id}") || u == format!("steam://run/{app_id}")
        })
    })
}

#[cfg(test)]
mod ipc_auth_tests {
    use super::*;

    #[test]
    fn activation_payload_preserves_legacy_messages_and_rejects_line_breaks() {
        let message = parse_request("steam://run/570").unwrap();
        assert_eq!(message.arg, "steam://run/570");
        assert!(message.activation_token.is_none());
        let message = parse_request(r#"activate ["show","desktop-123"]"#).unwrap();
        assert_eq!(message.arg, "show");
        assert_eq!(message.activation_token.as_deref(), Some("desktop-123"));
        assert!(parse_request(r#"activate ["show","bad\ntoken"]"#).is_none());
    }

    #[test]
    fn activation_forwarding_falls_back_to_a_legacy_listener() {
        let dir = std::env::temp_dir().join(format!("sir-links-legacy-test-{}", std::process::id()));
        let path = dir.join("links.token");
        let token = generate_token();
        write_token_file(&path, &token).unwrap();

        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let addr = listener.local_addr().unwrap();
        let receiver = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            stream.set_read_timeout(Some(LISTEN_TIMEOUT)).unwrap();
            let mut attempt = String::new();
            BufReader::new(stream).read_line(&mut attempt).unwrap();
            assert!(attempt.starts_with(&format!("{token} activate ")));

            let (stream, _) = listener.accept().unwrap();
            let (tx, rx) = mpsc::channel();
            accept_one(stream, &token, &tx).unwrap();
            let request = rx.recv().unwrap();
            assert_eq!(request.arg, "show");
            assert!(request.activation_token.is_none());
        });

        assert!(forward_with(addr, &path, "show", Some("desktop-123")).unwrap());
        receiver.join().unwrap();
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn authenticates_and_bounds_localhost_forwarding() {
        let dir = std::env::temp_dir().join(format!("sir-links-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let tok_path = dir.join("cfg").join("links.token");
        let token = generate_token();
        write_token_file(&tok_path, &token).unwrap();

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let f_mode = std::fs::metadata(&tok_path).unwrap().permissions().mode() & 0o777;
            let d_mode = std::fs::metadata(tok_path.parent().unwrap()).unwrap().permissions().mode() & 0o777;
            assert_eq!(f_mode, 0o600, "token file must be 0600");
            assert_eq!(d_mode, 0o700, "token dir must be 0700");
        }

        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let addr = listener.local_addr().unwrap();
        let (tx, rx) = mpsc::channel();
        let tok_srv = token.clone();
        std::thread::spawn(move || serve_listener(listener, tok_srv, tx, egui::Context::default()));

        {
            let mut s = TcpStream::connect(addr).unwrap();
            s.write_all(b"steam://rungameid/570\n").unwrap();
        }
        {
            let mut s = TcpStream::connect(addr).unwrap();
            let bad = "0".repeat(64);
            s.write_all(format!("{bad} steam://rungameid/570\n").as_bytes()).unwrap();
        }
        {
            let mut s = TcpStream::connect(addr).unwrap();
            s.write_all(format!("{token} GET / HTTP/1.1\n").as_bytes()).unwrap();
        }
        {
            let mut s = TcpStream::connect(addr).unwrap();
            let big = format!("{token} steam://rungameid/{}\n", "9".repeat(2500));
            let _ = s.write_all(big.as_bytes());
        }
        let idle = TcpStream::connect(addr).unwrap();
        let t0 = std::time::Instant::now();

        assert!(forward_with(addr, &tok_path, "show", None).unwrap());
        assert!(t0.elapsed() < Duration::from_secs(3), "idle client hung listener!");
        drop(idle);
        assert!(forward_with(addr, &tok_path, "steam://rungameid/570", Some("desktop-123")).unwrap());
        assert!(forward_with(addr, &tok_path, "https://evil.example", None).unwrap());

        let legacy = rx.recv_timeout(Duration::from_secs(1)).unwrap();
        assert_eq!(legacy.arg, "show");
        assert!(legacy.activation_token.is_none());
        let activated = rx.recv_timeout(Duration::from_secs(1)).unwrap();
        assert_eq!(activated.arg, "steam://rungameid/570");
        assert_eq!(activated.activation_token.as_deref(), Some("desktop-123"));
        assert_eq!(rx.recv_timeout(Duration::from_secs(1)).unwrap().arg, "show", "only links are passed on");
        assert!(rx.try_recv().is_err(), "no invalid/unauthenticated messages may pass");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_running_copy_takes_every_link() {
        let dir = std::env::temp_dir().join(format!("sir-links-odd-test-{}", std::process::id()));
        let path = dir.join("links.token");
        let token = generate_token();
        write_token_file(&path, &token).unwrap();
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let addr = listener.local_addr().unwrap();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || serve_listener(listener, token, tx, egui::Context::default()));
        let gets = |link: &str| {
            assert!(forward_with(addr, &path, link, None).unwrap(), "a second Aurora would start for {link:?}");
            rx.recv_timeout(Duration::from_secs(1)).unwrap().arg
        };

        // Passed on as they are; the running copy names those it can't follow.
        for link in [
            "steam://connect/1.2.3.4", "steam://connect/play.example.com", "steam://rungameid/13835128424026865664", "steam://run/x",
            "steam://install/abc", "steam://store/", "steam://run/440?x=1", "steam://joinlobby/440/1/2", STAY_HIDDEN,
        ] {
            assert_eq!(gets(link), link);
        }
        // Too long for one request, or two lines: only the window comes up.
        let link = |len: usize| format!("steam://run/440//{}", "a".repeat(len));
        assert_eq!(gets(&link(1900)), link(1900));
        assert_eq!(gets(&link(2100)), "show");
        assert_eq!(gets("steam://run/440\n--demo"), "show");
        // The longest link that fits, and one byte more.
        let longest = MAX_LINE_BYTES as usize - 64 - 2 - link(0).len();
        assert_eq!(gets(&link(longest)), link(longest));
        assert_eq!(gets(&link(longest + 1)), "show");

        // A copy that is closing takes nothing more: the later one goes on.
        drop(rx);
        assert!(!forward_with(addr, &path, "steam://run/440", None).unwrap());
        assert!(!forward_with(addr, &path, "show", Some("desktop-123")).unwrap());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn only_one_copy_holds_the_instance_lock() {
        let dir = std::env::temp_dir().join(format!("sir-instance-test-{}", std::process::id()));
        let path = dir.join("instance.lock");
        let first = lock_instance(&path).expect("the first copy gets the lock");
        assert_eq!(lock_instance(&path).err(), Some(LockError::Held));

        // The first copy still starts: the later one waits until it answers.
        let mut tries = 0;
        let mut answers = |after: u32| {
            tries += 1;
            tries > after
        };
        assert!(matches!(claim(&path, Duration::from_secs(20), || answers(1)), Instance::Exit));
        assert_eq!(tries, 2);
        // It never answers: the later one gives up, and starts nothing.
        assert!(matches!(claim(&path, Duration::ZERO, || false), Instance::NoAnswer));

        // It closes while the later one waits.
        let closing = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(60));
            drop(first);
        });
        let later = claim(&path, Duration::from_secs(20), || false);
        closing.join().unwrap();
        assert!(matches!(later, Instance::Primary(Some(_))));
        assert_eq!(lock_instance(&path).err(), Some(LockError::Held));
        drop(later);
        assert!(lock_instance(&path).is_ok(), "free again once the copy is gone");

        // No lock can be made here: Aurora starts all the same.
        assert!(matches!(claim(&path.join("instance.lock"), Duration::ZERO, || false), Instance::Primary(None)));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn two_people_on_one_computer_each_reach_their_own_copy() {
        let base = std::env::temp_dir().join(format!("sir-links-two-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        // Taken by the copy of the first one, or by another program.
        let taken = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let open = |name: &str| {
            let (dir, (tx, rx)) = (base.join(name), mpsc::channel());
            let (listener, token) = open_listener(&dir, taken).unwrap();
            std::thread::spawn(move || serve_listener(listener, token, tx, egui::Context::default()));
            (dir, rx)
        };
        let (first, second) = (open("first"), open("second"));
        assert_eq!(read_port(&first.0), Some(taken));
        assert_ne!(read_port(&second.0).unwrap(), taken);
        let gets = |rx: &mpsc::Receiver<LinkRequest>| rx.recv_timeout(Duration::from_secs(1)).unwrap().arg;
        assert!(forward_to_running(&second.0, "steam://run/620", Some("desktop-1")));
        assert_eq!([gets(&second.1), gets(&second.1)], [STAY_HIDDEN, "steam://run/620"]);
        assert!(first.1.try_recv().is_err() && second.1.try_recv().is_err());

        // An older Aurora ran on these settings since: it leaves a token alone.
        write_token_file(&second.0.join(TOKEN_FILE), &generate_token()).unwrap();
        assert_eq!(read_port(&second.0), None);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn a_copy_that_was_slow_gets_no_link_that_was_given_up() {
        let dir = std::env::temp_dir().join(format!("sir-links-slow-test-{}", std::process::id()));
        let (listener, token) = open_listener(&dir, 0).unwrap();
        // It gets no processor time: the lines wait in its socket.
        assert!(!forward_to_running(&dir, "steam://run/620", None));
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || serve_listener(listener, token, tx, egui::Context::default()));
        assert!(forward_to_running(&dir, "steam://run/620", None));
        let got: Vec<_> = std::iter::from_fn(|| rx.recv_timeout(Duration::from_millis(300)).ok()).map(|r| r.arg).collect();
        assert_eq!(got, [STAY_HIDDEN, STAY_HIDDEN, "steam://run/620"], "once, although it was tried twice");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_link_whose_answer_is_late_is_not_sent_again() {
        let dir = std::env::temp_dir().join(format!("sir-links-late-test-{}", std::process::id()));
        let (listener, token) = open_listener(&dir, 0).unwrap();
        let (tx, rx) = mpsc::channel();
        // It answers the first question, then stops.
        let copy = std::thread::spawn(move || {
            accept_one(listener.accept().unwrap().0, &token, &tx).unwrap();
            (listener, token, tx)
        });
        assert!(forward_to_running(&dir, "steam://run/620", None), "the copy has it");
        let (listener, token, tx) = copy.join().unwrap();
        accept_one(listener.accept().unwrap().0, &token, &tx).unwrap();
        assert_eq!(rx.try_iter().map(|r| r.arg).collect::<Vec<_>>(), [STAY_HIDDEN, "steam://run/620"]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// Best icon for a game: its main executable.
pub fn game_icon(app: Option<&model::OwnedApp>, install_dir: &std::path::Path) -> Option<PathBuf> {
    let exe = app?.launch.iter().find(|l| l.runs_on_this_os() && l.executable.to_lowercase().ends_with(".exe"))?;
    if exe.executable.is_empty()
        || exe.executable.contains('\0')
        || exe.executable.contains(':')
        || exe.executable.starts_with('/')
        || exe.executable.starts_with('\\')
    {
        return None;
    }
    let mut p = install_dir.to_path_buf();
    for seg in exe.executable.split(['/', '\\']) {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." {
            return None;
        }
        p.push(seg);
    }
    p.is_file().then_some(p)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steam_web_links_open_in_aurora() {
        let page = |u: &str| in_app(u).map(|(p, a)| (p, a.unwrap_or_default()));
        let p = |page: &str, arg: &str| Some((page.to_string(), arg.to_string()));
        assert_eq!(page("https://steamcommunity.com/profiles/76561198000000001"), p("profile", "76561198000000001"));
        // Custom profile URLs keep their name's case for Steam to resolve.
        assert_eq!(page("https://steamcommunity.com/id/MissColourz/"), p("profile", "id:MissColourz"));
        assert_eq!(page("https://steamcommunity.com/id/yayazzli/groupscommon/"), p("profile", "id:yayazzli/groupscommon"));
        assert_eq!(page("https://www.steamcommunity.com/id/x/games/?tab=all"), p("profile", "id:x/games"));
        assert_eq!(page("https://store.steampowered.com/app/570/Dota_2/"), p("store", "app:570"));
        assert_eq!(page("https://steamcommunity.com/sharedfiles/filedetails/?id=123"), p("workshop_item", "123"));
        assert_eq!(page("https://s.team/p/wvtr-qpnm/hjkmnpqr"), p("community", "add:https://s.team/p/wvtr-qpnm/hjkmnpqr"));
        assert_eq!(page("https://s.team/p/wvtr-qpnm"), p("profile", "76561202236144280"));
        assert_eq!((page("https://s.team/p/hello"), page("https://s.team/chat/AbCd")), (None, None));
        assert_eq!(page("https://example.com/id/x"), None);
        assert_eq!(page("https://steamcommunity.com/profiles/notanumber"), None);
    }

    const ME: u64 = 76561197960265729;
    const CHOICES: [WebPages; 4] = [WebPages::Own, WebPages::Steam, WebPages::Window, WebPages::Browser];

    #[test]
    fn an_address_of_steam_leads_where_the_setting_says() {
        let _one = WINDOW_IN_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        use_steam_pages(true);
        use_web(Web { me: ME, ..Web::default() });
        let leads = |url: &str, main: bool, online: bool| CHOICES.map(|choice| place_with(url, Web { choice, main, me: ME }, online).unwrap());
        let own = |page: &str| {
            let (page, arg) = page.split_once(' ').map_or((page, None), |(page, arg)| (page, Some(arg.to_string())));
            Place::Own(page.into(), arg)
        };
        let (store, community, help) = ("https://store.steampowered.com", "https://steamcommunity.com", "https://help.steampowered.com");
        let drawn = [
            (store, "/", "store"),
            (store, "/?l=french", "store"),
            (store, "/app/620/Portal_2/", "store app:620"),
            (store, "/agecheck/app/1091500/", "store app:1091500"),
            (store, "/specials", "store section:specials"),
            (store, "/explore/", "store discovery"),
            (store, "/explore/new/", "store section:new_releases"),
            (store, "/explore/upcoming/", "store section:coming_soon"),
            (store, "/search/", "store browse"),
            (store, "/search/?term=portal+2&snr=1_4_4__12", "store search:portal 2"),
            (store, "/search/?developer=Valve", "store developer:Valve"),
            (store, "/search/?tags=19", "store tag:19"),
            (store, "/search/?term=portal&category2=22", "store results:term=portal&category2=22"),
            (store, "/search/?supportedlang=french&term=hades&page=2&snr=1_7", "store results:term=hades&supportedlang=french"),
            (store, "/search/?tags=19,122&specials=1", "store results:specials=1&tags=19%2C122"),
            (store, "/search/?maxprice=free&category1=998&sort_by=Released_DESC", "store results:maxprice=free&category1=998&sort_by=Released_DESC"),
            (store, "/search/?filter=topsellers", "store results:filter=topsellers"),
            (store, "/wishlist/profiles/76561197960265729/", "store wishlist"),
            (store, "/wishlist/profiles/76561197960287930/", "store wishlist/76561197960287930"),
            (store, "/search/?franchise=Portal", "store franchise:Portal"),
            (store, "/points/shop", "store points"),
            (store, "/points/shop/app/620", "store points:620"),
            (store, "/charts/", "store charts:"),
            (store, "/charts/topselling/FR", "store charts:topselling/FR"),
            (community, "/", "community_home"),
            (community, "/?subsection=broadcasts", "community_home broadcasts"),
            (community, "/discussions/", "community_home discussions"),
            (community, "/market/", "market "),
            (community, "/market/search?appid=730&q=Redline", "market search/730/Redline"),
            (community, "/market/listings/440/Mann%20Co.%20Supply%20Crate%20Key", "market item/440/Mann Co. Supply Crate Key"),
            (community, "/workshop/", "workshop"),
            (community, "/app/620/", "hub 620"),
            (community, "/app/620/workshop/", "workshop 620"),
            (community, "/app/620/discussions/0/3001/", "thread https://steamcommunity.com/app/620/discussions/0/3001/"),
            (community, "/sharedfiles/filedetails/?id=123", "workshop_item 123"),
            (community, "/groups/steamclientbeta", "group steamclientbeta"),
            (community, "/profiles/76561197960287930/", "profile 76561197960287930"),
            (community, "/profiles/76561197960287930/recommended/", "profile 76561197960287930/reviews"),
            (community, "/profiles/76561197960287930/inventory/", "inventory 76561197960287930"),
            (community, "/profiles/76561197960287930/screenshots/", "user_files 76561197960287930/screenshots"),
            (community, "/id/GabeLoganNewell/badges/", "profile id:GabeLoganNewell/badges"),
            (community, "/profiles/76561197960265729/friends/", "community"),
            (community, "/my/friends/pending", "community invites"),
            (community, "/my/home", "community_home friends"),
            (community, "/my/gamecards/570/?border=1", "profile 76561197960265729/cards/570/foil"),
            (help, "/", "support"),
            (help, "/fr/", "support"),
            (help, "/wizard/HelpWithGame/?appid=620", "support game:620"),
            (help, "/fr/wizard/HelpWithGame/?appid=620", "support game:620"),
        ];
        for (host, path, page) in drawn {
            let url = format!("{host}{path}");
            assert_eq!(leads(&url, true, true), [own(page), Place::Main, own(page), own(page)], "{url}");
            // Big Picture and the other themes, and no connection: there is no such page.
            assert_eq!(leads(&url, false, true), [(); 4].map(|()| own(page)), "{url}");
            assert_eq!(leads(&url, true, false), [(); 4].map(|()| own(page)), "{url}");
        }
        let steams = [
            (store, "/sale/steamcontroller"),
            (store, "/hardware/steamdeck"),
            (store, "/category/action/"),
            (store, "/news/app/620"),
            (store, "/news/collection/steam/"),
            (store, "/curator/45255963/"),
            (store, "/bundle/232/"),
            (store, "/agecheck/bundle/232/"),
            (store, "/agecheck/sub/469/"),
            (store, "/sub/469"),
            (store, "/dlc/292030/"),
            (store, "/search/?term=portal&genre=Action"),
            (store, "/search/?filter=somethingnew"),
            (store, "/search/?tags=indie"),
            (store, "/account/"),
            (store, "/account/preferences/"),
            (store, "/digitalgiftcards/"),
            (community, "/games/620/announcements"),
            (community, "/tradeoffer/new/?partner=1"),
            (community, "/profiles/76561197960265729/tradeoffers/"),
            (community, "/profiles/76561197960287930/allcomments"),
            (community, "/profiles/76561197960287930/friends/"),
            (community, "/search/users/#text=gabe"),
            (community, "/discussions/forum/search/?q=portal"),
            (help, "/fr/wizard/HelpWithPurchase"),
            (help, "/fr/faqs/view/23B7-49AD-4A28-9590"),
        ];
        for (host, path) in steams {
            let url = format!("{host}{path}");
            assert_eq!(leads(&url, true, true), [Place::Main, Place::Main, Place::Window, Place::Browser], "{url}");
            assert_eq!(leads(&url, false, true), [Place::Window, Place::Window, Place::Window, Place::Browser], "{url}");
            assert_eq!(leads(&url, true, false), [(); 4].map(|()| Place::Browser), "{url}");
        }
        // A payment never begins in the main window.
        assert_eq!(leads("https://store.steampowered.com/cart/", true, true), [(); 4].map(|()| own("store cart")));
        for url in ["https://store.steampowered.com/steamaccount/addfunds", "https://store.steampowered.com/checkout/", "https://checkout.steampowered.com/checkout/?purchasetype=self"] {
            assert_eq!(leads(url, true, true), [Place::Window, Place::Window, Place::Window, Place::Browser], "{url}");
        }
        // Not Steam's, or not certainly.
        for url in ["https://www.valvesoftware.com/about", "https://partner.steamgames.com/", "https://steamcommunity.com.evil.example/market/", "https://login.steampowered.com/", "https://steamcommunity.com:8443/chat/"] {
            assert_eq!(leads(url, true, true), [(); 4].map(|()| Place::Browser), "{url}");
        }
        assert_eq!(leads("https://s.team/p/wvtr-qpnm", true, true), [(); 4].map(|()| own("profile 76561202236144280")));
        assert_eq!(place_with("steam://run/440", Web::default(), true), None);
        use_web(Web::default());
    }

    #[test]
    fn a_profile_under_its_chosen_name_is_the_same_profile() {
        let _one = WINDOW_IN_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        use_steam_pages(true);
        use_web(Web { me: ME, ..Web::default() });
        let page = |more: &str| in_app(&format!("https://steamcommunity.com/id/{more}")).map(|(page, arg)| format!("{page} {}", arg.unwrap_or_default()));
        assert_eq!([page("LinksMe/"), page("linksme/friends/"), page("linksfriend/inventory/")], [Some("profile id:LinksMe".into()), None, None]);
        // Steam leads there from the number. Another address says nothing.
        led(&format!("https://steamcommunity.com/profiles/{ME}/"), "https://steamcommunity.com/id/LinksMe/");
        led("https://steamcommunity.com/id/somebody/", "https://steamcommunity.com/id/linksother/");
        led(&format!("https://steamcommunity.com/profiles/{ME}/"), "https://steamcommunity.com/app/620/");
        learn_name("LinksFriend", 76561197960287930);
        for (more, own) in [
            ("LinksMe/", "profile 76561197960265729"),
            ("linksme/friends/", "community "),
            ("linksme/home/", "community_home friends"),
            ("linksme/edit/info", "profile edit/info"),
            ("linksme/stats/620/achievements/", "achievements 620"),
            ("linksfriend/inventory/", "inventory 76561197960287930"),
            ("linksfriend/screenshots/?p=2", "user_files 76561197960287930/screenshots"),
            ("linksfriend/stats/620/achievements/", "achievements 620/76561197960287930"),
        ] {
            assert_eq!(page(more).as_deref(), Some(own), "{more}");
        }
        assert_eq!((page("linksfriend/friends/"), page("linksother/inventory/")), (None, None));
        for (more, part) in [("linksme/", Feature::Profile), ("linksme/friends/", Feature::Friends), ("linksfriend/", Feature::Friends), ("linksother/", Feature::Friends)] {
            assert_eq!(part_of(&format!("https://steamcommunity.com/id/{more}"), ME), Some(part), "{more}");
        }
        use_web(Web::default());
    }

    #[test]
    fn steams_pages_take_the_place_of_aurora_if_they_were_chosen() {
        let web = |choice| Web { choice, main: true, me: ME };
        let instead = |page: &str, arg: &str| instead_with(page, Some(arg).filter(|arg| !arg.is_empty()), web(WebPages::Steam), true);
        let store = |path: &str| Some(format!("https://store.steampowered.com/{path}"));
        let community = |path: &str| Some(format!("https://steamcommunity.com/{path}"));
        for (page, arg, url) in [
            ("store", "", store("")),
            ("store", "app:620", store("app/620/")),
            ("store", "search:portal 2", store("search/?term=portal+2")),
            ("store", "wishlist", store("wishlist/profiles/76561197960265729/")),
            ("store", "wishlist/76561197960287930", store("wishlist/profiles/76561197960287930/")),
            ("store", "franchise:Portal", store("search/?franchise=Portal")),
            ("store", "results:term=portal&category2=22", store("search/?term=portal&category2=22")),
            ("community_home", "", community("")),
            ("community", "", community("profiles/76561197960265729/friends/")),
            ("profile", "", community("profiles/76561197960265729/")),
            ("profile", "edit/privacy", community("profiles/76561197960265729/edit/settings")),
            ("profile", "76561197960287930/games", community("profiles/76561197960287930/games/?tab=all")),
            ("profile", "id:gabe/cards/570/foil", community("id/gabe/gamecards/570/?border=1")),
            ("market", "", community("market/")),
            ("support", "game:620", Some("https://help.steampowered.com/wizard/HelpWithGame/?appid=620".into())),
            // What does something, a chat, a request to the support, and what is paid.
            ("community_home", "watch:76561197960287930", None),
            ("community", "76561197960287930", None),
            ("community", "add:https://s.team/p/wvtr-qpnm/hjkmnpqr", None),
            ("support", "ticket:HT-1", None),
            // One's own achievements, and a place in the queue.
            ("achievements", "620", None),
            ("achievements", "620/76561197960287930", community("profiles/76561197960287930/stats/620/")),
            ("store", "discovery", store("explore/")),
            ("store", "discovery/3", None),
            ("store", "cart", None),
            ("library", "620", None),
            ("downloads", "", None),
            ("web", "https://store.steampowered.com/", None),
        ] {
            assert_eq!(instead(page, arg), url, "{page} {arg}");
        }
        for choice in [WebPages::Own, WebPages::Window, WebPages::Browser] {
            assert_eq!(instead_with("store", None, web(choice), true), None, "{choice:?}");
        }
        assert_eq!(instead_with("store", None, web(WebPages::Steam), false), None, "offline");
        assert_eq!(instead_with("store", None, Web { main: false, ..web(WebPages::Steam) }, true), None, "in Big Picture");
    }

    #[test]
    fn pages_for_the_main_window_wait_for_the_app() {
        let _one = WINDOW_IN_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        use_web_window(Some(&client::Client::from_sender(tx)));
        let mut steps = |choice, open: &dyn Fn()| {
            use_web(Web { choice, main: true, me: ME });
            open();
            let hints = [where_it_opens(), where_opens("https://store.steampowered.com/cart")];
            use_web(Web::default());
            let steps: Vec<_> = take_pages().into_iter().filter_map(|step| if let extensions::Action::Navigate { page, arg } = step { Some((page, arg.unwrap_or_default())) } else { None }).collect();
            let window: Vec<_> = std::iter::from_fn(|| rx.try_recv().ok()).filter_map(|asked| if let client::Command::OpenWebPage(page) = asked { Some(page.url) } else { None }).collect();
            (steps, window, hints)
        };
        let step = |page: &str, arg: &str| (page.to_string(), arg.to_string());
        let here = ["Opens Steam's page", "Opens in a window of Aurora"];
        // Steam's page of a game, and the cart.
        let both = || assert!(open_http("http://store.steampowered.com/app/620/") && open_http("https://store.steampowered.com/cart"));
        let (game, cart) = ("https://store.steampowered.com/app/620/", "https://store.steampowered.com/cart");
        for choice in [WebPages::Own, WebPages::Steam] {
            assert_eq!(steps(choice, &both), (vec![step("web", game)], vec![cart.into()], here));
        }
        assert_eq!(steps(WebPages::Window, &both), (vec![], vec![game.into(), cart.into()], [here[1]; 2]));
        // A link that leads to either.
        let help = || open_link("https://help.steampowered.com/");
        assert_eq!(steps(WebPages::Own, &help), (vec![step("support", "")], vec![], here));
        assert_eq!(steps(WebPages::Steam, &help), (vec![step("web", "https://help.steampowered.com/")], vec![], here));
        use_web_window(None);
    }

    #[test]
    fn parses_links() {
        assert_eq!(parse("steam://rungameid/570"), Some(Link::Run(570)));
        assert_eq!(parse("\"steam://launch/730/\""), Some(Link::Run(730)));
        assert_eq!(parse("steam://install/440"), Some(Link::Install(440)));
        assert_eq!(parse("steam://store/620"), Some(Link::Store(620)));
        assert_eq!(parse("steam://open/downloads"), Some(Link::Page("downloads")));
        assert_eq!(parse("steam://open/media"), Some(Link::Page("screenshots")));
        assert_eq!((parse("steam://open/recording/620"), parse("steam://open/recording/x")), (Some(Link::Recording(620)), Some(Link::Unsupported)));
        assert_eq!((parse("steam://open/friends"), parse("steam://friends")), (Some(Link::Friends), Some(Link::Friends)));
        assert_eq!(
            parse("steam://connect/198.51.100.1:27015"),
            Some(Link::Connect { addr: "198.51.100.1:27015".into(), password: None })
        );
        assert_eq!(
            parse("steam://connect/play.example.com:27015/secret"),
            Some(Link::Connect { addr: "play.example.com:27015".into(), password: Some("secret".into()) })
        );
        assert_eq!(parse("steam://broadcast/watch/76561198000000001"), Some(Link::Watch(76561198000000001)));
        assert_eq!(parse("steam://broadcast/watch/me"), Some(Link::Unsupported));
        assert_eq!(parse("steam://cdkeys/17330"), Some(Link::CdKeys(17330)));
        let connect = |addr: &str| Some(Link::Connect { addr: addr.into(), password: None });
        assert_eq!(parse("steam://connect/1.2.3.4"), connect("1.2.3.4:27015"));
        assert_eq!(parse("steam://connect/play.example.com/"), connect("play.example.com:27015"));
        assert_eq!(parse("steam://connect/[2001:db8::1]"), connect("[2001:db8::1]:27015"));
        assert_eq!(parse("steam://connect/[2001:db8::1]:27016"), connect("[2001:db8::1]:27016"));
        assert_eq!(parse("steam://open/main"), Some(Link::Show));
        assert_eq!(parse("steam://openurl/https://store.steampowered.com/sale/nextfest?l=french"), Some(Link::Web("https://store.steampowered.com/sale/nextfest?l=french".into())));
        for link in [
            "steam://connect/1.2.3.4:27015;quit", "steam://connect/1.2.3.4:", "steam://connect/2001:db8::1", "steam://connect/", "steam://run/x",
            "steam://rungameid/13835128424026865664", "steam://joinlobby/440/1/2", "steam://rungame/440/1/+connect", "steam://nav/console", "steam://openurl/https://example.com/", "steam://openurl/file:///etc/passwd", "steam://openurl",
        ] {
            assert_eq!(parse(link), Some(Link::Unsupported), "{link}");
            assert!(!is_aurora_link(link), "{link}");
        }
        assert_eq!(parse("https://example.com"), None);
        assert!(shortcut_runs("[InternetShortcut]\r\nURL=steam://rungameid/570\r\n", 570));
        assert!(!shortcut_runs("[InternetShortcut]\r\nURL=steam://rungameid/5700\r\n", 570));
    }

    #[test]
    fn reopening_a_steam_link_tab_does_not_replay_the_command() {
        assert_eq!(retained_page_arg("library", Some("install:440")), Some("440"));
        assert_eq!(retained_page_arg("library", Some("uninstall:440")), Some("440"));
        assert_eq!(retained_page_arg("library", Some("verify:440")), Some("440"));
        assert_eq!(retained_page_arg("library", Some("resetargs:440")), Some("440"));
        assert_eq!(retained_page_arg("library", Some("col:uc-1")), Some("col:uc-1"));
        assert_eq!(retained_page_arg("library", Some("ask-verify:440")), Some("440"));
        assert_eq!(retained_page_arg("servers", Some("connect:play.example.com:27015")), None);
        assert_eq!(retained_page_arg("store", Some("app:440")), Some("app:440"));
    }

    #[test]
    fn recognizes_supported_game_links_for_the_overlay() {
        assert!(is_aurora_link("steam://store/620"));
        assert!(is_aurora_link("steam://open/downloads"));
        assert!(is_aurora_link("https://store.steampowered.com/app/620/"));
        assert!(!is_aurora_link("steam://unknown"));
        assert!(!is_aurora_link("https://example.org/"));
    }

    #[test]
    fn profile_pages_only_for_players() {
        let url = profile_url("76561197999984396").unwrap();
        assert_eq!(url, "https://steamcommunity.com/profiles/76561197999984396");
        assert!(validate_http_url(&url).is_some());
        // Nobody, a lobby, a group, and things that aren't a Steam ID.
        for bad in ["0", "76561197960265728", "109775240917155840", "103582791429521412", "", "https://example.org/", "76561197999984396/../x"] {
            assert_eq!(profile_url(bad), None, "{bad}");
        }
    }

    #[test]
    fn steam_profile_protocol_links_open_the_native_profile() {
        let expected = Some(("profile".to_string(), Some("76561197999984396".to_string())));
        assert_eq!(in_app("steam://url/SteamIDPage/76561197999984396"), expected);
        assert_eq!(in_app("steam://openurl/https://steamcommunity.com/profiles/76561197999984396"), expected);
        let cards = |arg: &str| Some(("profile".to_string(), Some(arg.to_string())));
        assert_eq!(in_app("https://steamcommunity.com/id/x/gamecards/570/"), cards("id:x/cards/570"));
        assert_eq!(in_app("https://steamcommunity.com/profiles/76561197999984396/gamecards/570?border=1"), cards("76561197999984396/cards/570/foil"));
        assert!(!is_aurora_link("steam://url/SteamIDPage/not-an-id"));
        assert!(!is_aurora_link("steam://openurl/https://example.org/"));
    }

    #[test]
    fn the_session_gets_the_pages_of_steam() {
        let _one = WINDOW_IN_TESTS.lock().unwrap();
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        use_web_window(Some(&client::Client::from_sender(tx)));
        assert!(open_http("http://steamcommunity.com/market/search?q=a b"));
        assert!(open_http("https://store.steampowered.com/cart"));
        assert!(!open_http("steam://run/440"));
        use_web_window(None);
        let Some(client::Command::OpenWebPage(page)) = rx.try_recv().ok() else { panic!("no page") };
        assert_eq!(page.url, "https://steamcommunity.com/market/search?q=a%20b");
        assert_eq!(page.words.split('\t').count(), 13);
        assert!(matches!(rx.try_recv(), Ok(client::Command::OpenWebPage(page)) if page.url == "https://store.steampowered.com/cart"));
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn family_view_keeps_addresses_closed_too() {
        let settings = model::parental::Settings { features: Feature::Store.bit(), ..Default::default() };
        let limits = (model::parental::Parental { settings: Some(settings.into()), ..Default::default() }, 5);
        for (url, closed) in [
            ("https://store.steampowered.com/cart", None),
            ("https://steamcommunity.com/market/", Some(Feature::Community)),
            ("https://example.com/", Some(Feature::Browser)),
            ("https://help.steampowered.com/", None),
            // What only looks like an address that is always open.
            ("https://help.steampowered.com:x@example.com/", Some(Feature::Browser)),
            ("https://store.steampowered.com/legal/../account/", Some(Feature::Profile)),
            ("https://store.steampowered.com/legal/%2e%2E/account/", Some(Feature::Profile)),
            ("https:\\\\help.steampowered.com\\..\\..\\", None),
            (&with_query("https://steamcommunity.com/linkfilter/", &[("u", "https://example.com/")]), Some(Feature::Browser)),
        ] {
            assert_eq!(closed_part(&limits, url, false), closed, "{url}");
            // The browser of the desktop leads anywhere.
            assert_eq!(closed_part(&limits, url, true), closed.or(Some(Feature::Browser)), "{url}");
        }
        assert_eq!(closed_part(&(Default::default(), 5), "https://example.com/", true), None);
    }

    #[test]
    fn a_closed_address_is_kept_for_the_question() {
        let _one = WINDOW_IN_TESTS.lock().unwrap();
        let settings = model::parental::Settings { features: Feature::Store.bit(), ..Default::default() };
        limit(Some((model::parental::Parental { settings: Some(settings.into()), ..Default::default() }, 5)));
        use_web_window(None);
        // Nothing but the browser could show the first one, as before the first frame.
        for (url, part) in [("https://store.steampowered.com/sale/nextfest", Feature::Browser), ("https://steamcommunity.com/market/", Feature::Community)] {
            assert!(open_http(url) && has_refused());
            assert_eq!(take_refused(), Some((part, url.into())));
        }
        limit(None);
        assert!(!has_refused());
    }

    #[test]
    fn validates_http_urls_and_youtube_ids() {
        assert!(validate_http_url("https://store.steampowered.com/app/440").is_some());
        assert!(validate_http_url("http://example.com/path?q=1").is_some());
        for bad in [
            "",
            "file:///etc/passwd",
            "file://attacker/share/a.exe",
            r"\\attacker\share\a.exe",
            r"http:\\attacker\share",
            "http:/attacker/share",
            "https://",
            "http://",
            "javascript:alert(1)",
            "ms-msdt:/id PCWDiagnostic",
            "search-ms:query=calc",
            "steam://run/440",
            "https://example.com/\nfoo",
        ] {
            assert!(validate_http_url(bad).is_none(), "should reject {bad:?}");
        }
        assert_eq!(valid_youtube_id("dQw4w9WgXcQ"), Some("dQw4w9WgXcQ"));
        assert_eq!(valid_youtube_id("ZF09w_v7-hw"), Some("ZF09w_v7-hw"));
        for bad_yt in ["", "abc&list=evil", "../x", "a/b", "a?b=1", "a b"] {
            assert!(valid_youtube_id(bad_yt).is_none(), "should reject yt id {bad_yt:?}");
        }
    }

    #[test]
    fn file_image_loader_is_disabled() {
        let ctx = egui::Context::default();
        egui_extras::install_image_loaders(&ctx);
        for uri in ["file:///etc/passwd", "file://attacker/share/pwn.png", "https://example.com/a.svg"] {
            let res = ctx.try_load_bytes(uri);
            assert!(matches!(res, Err(egui::load::LoadError::NoMatchingBytesLoader)), "expected NoMatchingBytesLoader for {uri}, got {:?}", res.err());
        }
    }

    #[test]
    fn aurora_logo_svg_loads() {
        let ctx = egui::Context::default();
        egui_extras::install_image_loaders(&ctx);
        ctx.include_bytes(ui::brand::LOGO_URI, ui::brand::LOGO_SVG);
        let poll = ctx.try_load_image(ui::brand::LOGO_URI, egui::SizeHint::Size { width: 32, height: 32, maintain_aspect_ratio: true });
        assert!(matches!(poll, Ok(egui::load::ImagePoll::Ready { .. })), "expected Aurora SVG logo to decode, got {:?}", poll.err());
    }
}

#[cfg(test)]
mod deck_launch_tests {
    use super::*;

    #[test]
    fn deck_flags_request_distinct_preview_modes() {
        assert_eq!(big_picture_request(["--steam-deck"]), Some(DECK_PREVIEW));
        assert_eq!(big_picture_request(["--steam-deck=window"]), Some(DECK_PREVIEW_WINDOW));
        assert_eq!(big_picture_request(["--bigpicture=window", "--steam-deck"]), Some(DECK_PREVIEW_WINDOW));
        assert_eq!(big_picture_request(["--bigpicture"]), Some(BIG_PICTURE));
        assert_eq!(big_picture_request(["--steam-deckish"]), None);
        assert!(is_allowed_payload(DECK_PREVIEW));
        assert!(is_allowed_payload(DECK_PREVIEW_WINDOW));
    }
}
