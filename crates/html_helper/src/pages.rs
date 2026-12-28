//! Steam's own web pages in windows of Aurora, signed in with the app's web
//! session.
//!
//! The session comes in on stdin and stays in memory. The web context is a
//! private one: nothing of it is written to disk, and it ends with this
//! process, when the last window closes or the app ends. Only the hosts that
//! the app names are shown. Every other address goes back to the app, which
//! opens it in the browser of the desktop. The exception is a payment, see
//! [`Payment`]: the app never learns where that leads, and it goes on when the
//! app ends, because it would be lost halfway.
//!
//! With `--pages --hidden <file>` the first page has no window: the app draws it
//! inside its own. `hidden.rs` has that part and the lines for it.
//!
//! One line each, UTF-8:
//!   stdin  <- `HOST <host>`: its https pages are shown here
//!             `PAYING <host/path>`: a payment begins on this page and those below it
//!             `LIMITS <parts> <account>`: Family View closes these parts of Steam,
//!             one bit each, for this account. Their pages go back with `LINK`
//!             `COOKIE <host> <name> <value>`: only for a host named before
//!             `LANGUAGES <fr en ...>`, `WORDS <tab between them, see Word>`
//!             `LOAD <url>` | `CLOSE`, which the end of stdin stands for as well
//!   stdout -> `SHOWN <url>`: the page of a `LOAD` has begun to show, was
//!             given away with `LINK`, or its window was closed
//!             `FAILED <url>`: the page of a `LOAD` cannot be shown
//!             `FRONT <title>`: the window with this title was open already
//!             and wants to be in front
//!             `PAYMENT`: what is paid for may be bought now: a window with
//!             a payment came back to Steam, lost the keyboard or was closed
//!             `LINK <url>` | `CLOSED`

use super::{emit, hidden};
use super::linux::{open_webkit, sym, uri_to_string};
use std::cell::{Cell, RefCell};
use std::ffi::{CStr, CString, c_char, c_int, c_uint, c_ulong, c_void};
use std::fs::File;
use std::io::BufRead;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

pub(super) type Ptr = *mut c_void;
pub(super) type Str = *const c_char;
pub(super) type Later = unsafe extern "C" fn(Ptr) -> c_int;

/// The functions of the installed libraries, found by their own names through
/// WebKitGTK, which brings GTK, GLib, Cairo and its own libsoup with it.
macro_rules! library {
    ($api:ident: $($name:ident($($arg:ty),*) $(-> $ret:ty)?;)*) => {
        pub(super) struct $api { $(pub(super) $name: unsafe extern "C" fn($($arg),*) $(-> $ret)?,)* }

        impl $api {
            pub(super) fn load() -> Option<Self> {
                unsafe {
                    let webkit = open_webkit();
                    if webkit.is_null() {
                        return None;
                    }
                    Some(Self { $($name: sym(webkit, CStr::from_bytes_with_nul(concat!(stringify!($name), "\0").as_bytes()).ok()?)?,)* })
                }
            }
        }
    };
}
pub(super) use library;

library! { Api:
    g_idle_add(Later, Ptr) -> c_uint;
    g_timeout_add(c_uint, Later, Ptr) -> c_uint;
    g_set_prgname(Str);
    g_signal_connect_data(Ptr, Str, *const c_void, Ptr, *const c_void, c_int) -> c_ulong;

    gtk_init_check(*mut c_int, *mut *mut *mut c_char) -> c_int;
    gtk_main();
    gtk_main_quit();
    gtk_window_new(c_int) -> Ptr;
    gtk_window_set_title(Ptr, Str);
    gtk_window_get_title(Ptr) -> Str;
    gtk_window_set_titlebar(Ptr, Ptr);
    gtk_window_set_default_size(Ptr, c_int, c_int);
    gtk_window_present(Ptr);
    gtk_window_iconify(Ptr);
    gtk_window_maximize(Ptr);
    gtk_window_unmaximize(Ptr);
    gtk_window_is_maximized(Ptr) -> c_int;
    gtk_container_add(Ptr, Ptr);
    gtk_box_new(c_int, c_int) -> Ptr;
    gtk_box_pack_start(Ptr, Ptr, c_int, c_int, c_uint);
    gtk_button_new() -> Ptr;
    gtk_drawing_area_new() -> Ptr;
    gtk_spinner_new() -> Ptr;
    gtk_spinner_start(Ptr);
    gtk_spinner_stop(Ptr);
    gtk_label_new(Str) -> Ptr;
    gtk_label_set_text(Ptr, Str);
    gtk_label_set_ellipsize(Ptr, c_int);
    gtk_label_set_xalign(Ptr, f32);
    gtk_label_set_line_wrap(Ptr, c_int);
    gtk_label_set_line_wrap_mode(Ptr, c_int);
    gtk_widget_show_all(Ptr);
    gtk_widget_destroy(Ptr);
    gtk_widget_grab_focus(Ptr);
    gtk_widget_set_focus_on_click(Ptr, c_int);
    gtk_widget_set_name(Ptr, Str);
    gtk_widget_set_halign(Ptr, c_int);
    gtk_widget_set_valign(Ptr, c_int);
    gtk_widget_set_sensitive(Ptr, c_int);
    gtk_widget_set_size_request(Ptr, c_int, c_int);
    gtk_widget_set_tooltip_text(Ptr, Str);
    gtk_widget_set_no_show_all(Ptr, c_int);
    gtk_widget_set_visible(Ptr, c_int);
    gtk_widget_get_accessible(Ptr) -> Ptr;
    gtk_widget_get_style_context(Ptr) -> Ptr;
    gtk_style_context_get_state(Ptr) -> c_uint;
    gtk_style_context_get_color(Ptr, c_uint, *mut Rgba);
    gtk_style_context_add_class(Ptr, Str);
    gtk_style_context_remove_class(Ptr, Str);
    gtk_style_context_add_provider_for_screen(Ptr, Ptr, c_uint);
    gtk_css_provider_new() -> Ptr;
    gtk_css_provider_load_from_data(Ptr, Str, isize, *mut Ptr) -> c_int;
    gtk_clipboard_get_default(Ptr) -> Ptr;
    gtk_clipboard_set_text(Ptr, Str, c_int);
    gdk_display_get_default() -> Ptr;
    gdk_screen_get_default() -> Ptr;
    gdk_event_get_keyval(Ptr, *mut c_uint) -> c_int;
    gdk_event_get_state(Ptr, *mut c_uint) -> c_int;
    gdk_event_get_button(Ptr, *mut c_uint) -> c_int;
    atk_object_set_name(Ptr, Str);

    cairo_set_source_rgba(Ptr, f64, f64, f64, f64);
    cairo_set_line_width(Ptr, f64);
    cairo_set_line_cap(Ptr, c_int);
    cairo_set_line_join(Ptr, c_int);
    cairo_move_to(Ptr, f64, f64);
    cairo_line_to(Ptr, f64, f64);
    cairo_arc(Ptr, f64, f64, f64, f64, f64);
    cairo_rectangle(Ptr, f64, f64, f64, f64);
    cairo_stroke(Ptr);
    cairo_fill(Ptr);

    soup_cookie_new(Str, Str, Str, Str, c_int) -> Ptr;
    soup_cookie_set_secure(Ptr, c_int);
    soup_cookie_set_http_only(Ptr, c_int);
    soup_cookie_set_same_site_policy(Ptr, c_int);
    soup_cookie_free(Ptr);

    webkit_web_context_new_ephemeral() -> Ptr;
    webkit_web_context_set_sandbox_enabled(Ptr, c_int);
    webkit_web_context_get_website_data_manager(Ptr) -> Ptr;
    webkit_web_context_get_cookie_manager(Ptr) -> Ptr;
    webkit_web_context_set_preferred_languages(Ptr, *const Str);
    webkit_website_data_manager_set_tls_errors_policy(Ptr, c_int);
    webkit_cookie_manager_add_cookie(Ptr, Ptr, Ptr, unsafe extern "C" fn(Ptr, Ptr, Ptr), Ptr);
    webkit_web_view_new_with_context(Ptr) -> Ptr;
    webkit_web_view_new_with_related_view(Ptr) -> Ptr;
    webkit_web_view_get_settings(Ptr) -> Ptr;
    webkit_settings_set_javascript_can_open_windows_automatically(Ptr, c_int);
    webkit_web_view_get_user_content_manager(Ptr) -> Ptr;
    webkit_user_content_manager_add_style_sheet(Ptr, Ptr);
    webkit_user_content_manager_add_script(Ptr, Ptr);
    webkit_user_script_new(Str, c_int, c_int, *const Str, *const Str) -> Ptr;
    webkit_user_style_sheet_new(Str, c_int, c_int, *const Str, *const Str) -> Ptr;
    webkit_web_view_load_uri(Ptr, Str);
    webkit_web_view_load_alternate_html(Ptr, Str, Str, Str);
    webkit_web_view_stop_loading(Ptr);
    webkit_web_view_reload(Ptr);
    webkit_web_view_go_back(Ptr);
    webkit_web_view_go_forward(Ptr);
    webkit_web_view_can_go_forward(Ptr) -> c_int;
    webkit_web_view_is_loading(Ptr) -> c_int;
    webkit_web_view_get_uri(Ptr) -> Str;
    webkit_web_view_get_title(Ptr) -> Str;
    webkit_web_view_get_tls_info(Ptr, *mut Ptr, *mut c_uint) -> c_int;
    webkit_web_view_get_window_properties(Ptr) -> Ptr;
    webkit_web_view_get_back_forward_list(Ptr) -> Ptr;
    webkit_back_forward_list_get_current_item(Ptr) -> Ptr;
    webkit_back_forward_list_get_back_item(Ptr) -> Ptr;
    webkit_back_forward_list_item_get_uri(Ptr) -> Str;
    webkit_window_properties_get_geometry(Ptr, *mut [c_int; 4]);
    webkit_navigation_policy_decision_get_navigation_action(Ptr) -> Ptr;
    webkit_navigation_action_get_request(Ptr) -> Ptr;
    webkit_navigation_action_get_navigation_type(Ptr) -> c_int;
    webkit_navigation_action_is_user_gesture(Ptr) -> c_int;
    webkit_navigation_action_is_redirect(Ptr) -> c_int;
    webkit_navigation_action_get_mouse_button(Ptr) -> c_uint;
    webkit_navigation_action_get_modifiers(Ptr) -> c_uint;
    webkit_response_policy_decision_get_request(Ptr) -> Ptr;
    webkit_response_policy_decision_is_mime_type_supported(Ptr) -> c_int;
    webkit_response_policy_decision_is_main_frame_main_resource(Ptr) -> c_int;
    webkit_policy_decision_ignore(Ptr);
    webkit_uri_request_get_uri(Ptr) -> Str;
    webkit_download_get_request(Ptr) -> Ptr;
    webkit_download_get_web_view(Ptr) -> Ptr;
    webkit_download_cancel(Ptr);
}

static API: OnceLock<Api> = OnceLock::new();

pub(super) fn api() -> &'static Api {
    API.get().expect("loaded before the first window")
}

#[repr(C)]
#[derive(Default)]
pub(super) struct Rgba {
    pub(super) red: f64,
    pub(super) green: f64,
    pub(super) blue: f64,
    pub(super) alpha: f64,
}

/// What the app says in the language of its interface, in this order.
#[derive(Clone, Copy, PartialEq)]
enum Word {
    Back,
    Forward,
    Reload,
    Copied,
    NotSecure,
    Minimize,
    Maximize,
    Close,
    BadCertificate,
    Crashed,
    ReloadIt,
    OtherSite,
    Refused,
}

enum Line {
    Host(String),
    Paying(String),
    Limits(Limits),
    Cookie { host: String, name: CString, value: CString },
    Languages(Vec<CString>),
    Words(Vec<CString>),
    Load(CString),
    Close,
    Hidden(hidden::Line),
}

fn parse(line: &str) -> Option<Line> {
    let (verb, rest) = line.split_once(' ').unwrap_or((line, ""));
    let c = |s: &str| CString::new(s).ok();
    Some(match verb {
        "HOST" if !rest.is_empty() => Line::Host(rest.into()),
        "PAYING" if !rest.is_empty() => Line::Paying(rest.into()),
        "LIMITS" => {
            let (closed, me) = rest.split_once(' ')?;
            Line::Limits(Limits { closed: closed.parse().ok()?, me: me.parse().ok()? })
        }
        "COOKIE" => {
            let mut parts = rest.splitn(3, ' ');
            let (host, name, value) = (parts.next()?, parts.next()?, parts.next()?);
            Line::Cookie { host: host.into(), name: c(name)?, value: c(value)? }
        }
        "LANGUAGES" => Line::Languages(rest.split(' ').filter_map(c).collect()),
        "WORDS" => Line::Words(rest.split('\t').filter_map(c).collect()),
        "LOAD" if !rest.is_empty() => Line::Load(c(rest)?),
        "CLOSE" => Line::Close,
        _ => return hidden::parse(line).map(Line::Hidden),
    })
}

/// Whether a window has a payment in it. Then it also shows pages of other
/// sites, because PayPal, a bank or another service has to be asked on its own
/// pages and leads back to Steam afterwards.
///
/// - It begins when one of Steam's own pages for it is shown, never elsewhere.
/// - Then every https page may follow: by a redirect, a form, a link or a script.
/// - A window that a page opens goes on with the payment of its opener.
/// - It ends with any other page of Steam, or with the window.
///
/// Files, plain http and other programs are refused, see [`refuse`]. A link that
/// only leaves Steam's page, such as its legal terms, goes to the browser as ever.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Payment {
    None,
    On,
    /// Steam has the window back. Other sites are in its history, but not for it any more.
    Over,
}

impl Payment {
    /// The state after the page at `url` has come to show.
    fn after(self, url: &str, hosts: &[String], paying: &[String]) -> Self {
        match url.strip_prefix("https://") {
            Some(page) if paying.iter().any(|p| below(page, p)) => Self::On,
            Some(page) if self == Self::On && hosts.iter().any(|h| below(page, h)) => Self::Over,
            _ => self,
        }
    }
}

/// What Family View closes for the account: parts of Steam, one bit each. They stay
/// for as long as this process: when they change, the app starts another one.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Limits {
    closed: u32,
    me: model::SteamId,
}

impl Limits {
    fn close(self, url: &str) -> bool {
        self.closed != 0 && model::parental::feature_of_url(url, self.me).is_some_and(|part| self.closed & part.bit() != 0)
    }
}

#[derive(Debug, PartialEq)]
enum Place {
    /// An https page of a named host, or something inside such a page.
    Here,
    /// A page of a named host that Family View closes. The app asks for the PIN.
    Closed,
    /// An https page of another site that a payment leads to.
    ForPayment,
    /// A page of a named host by plain http: this is its https address.
    Secure(String),
    /// Another site by plain http in a payment: nobody can tell whose page that is.
    Unprotected,
    /// Anything else on the web.
    Elsewhere,
    /// Another protocol, such as `steam://`.
    OtherProtocol,
}

/// Whether the address `rest`, without its scheme, is `page` or below it.
fn below(rest: &str, page: &str) -> bool {
    rest.strip_prefix(page).is_some_and(|more| more.is_empty() || more.starts_with(['/', '?', '#']))
}

/// Whether one of the pages for a payment, such as `store.steampowered.com/cart`, is on `host`.
fn takes_payments(host: &str, paying: &[String]) -> bool {
    paying.iter().any(|page| page.split('/').next() == Some(host))
}

/// WebKit has already written `url` in its normal form, so the host is exact:
/// a port, a user name or a host that only looks alike is another site.
fn place(url: &str, hosts: &[String], payment: Payment, limits: Limits) -> Place {
    let named = |rest: &str| hosts.iter().any(|h| below(rest, h));
    let paying = payment == Payment::On;
    if url.split_once("://").is_some_and(|(scheme, rest)| matches!(scheme, "http" | "https") && named(rest)) && limits.close(url) {
        Place::Closed
    } else if let Some(rest) = url.strip_prefix("https://") {
        if named(rest) { Place::Here } else if paying { Place::ForPayment } else { Place::Elsewhere }
    } else if let Some(rest) = url.strip_prefix("http://") {
        if named(rest) { Place::Secure(format!("https://{rest}")) } else if paying { Place::Unprotected } else { Place::Elsewhere }
    } else if ["about:", "data:", "blob:"].iter().any(|inside| url.starts_with(inside)) {
        Place::Here
    } else {
        Place::OtherProtocol
    }
}

/// Whose page this is: the whole host with its port, or the address itself when it has no host.
fn site(url: &str) -> &str {
    url.strip_prefix("https://").map_or(url, host)
}

/// The host with its port, of an address without its scheme.
fn host(rest: &str) -> &str {
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    host.rsplit('@').next().unwrap_or_default()
}

/// The host of an address that was refused, or the protocol of another program.
fn refused(url: &str) -> &str {
    match url.split_once("://") {
        Some(("http" | "https", rest)) => host(rest),
        _ => url.split_inclusive(':').next().unwrap_or_default(),
    }
}

#[derive(Default)]
struct App {
    context: Cell<Ptr>,
    hosts: RefCell<Vec<String>>,
    paying: RefCell<Vec<String>>,
    limits: Cell<Limits>,
    /// The name that the account has chosen for the address of its profile, once Steam has led there.
    name: RefCell<String>,
    words: RefCell<Vec<CString>>,
    /// The window that `LOAD` uses, as Steam has one. The others were opened by pages.
    main: Cell<Option<&'static Page>>,
    pages: RefCell<Vec<&'static Page>>,
    /// Cookies on their way to WebKit, and the page that waits for them.
    cookies: Cell<usize>,
    waiting: RefCell<Option<CString>>,
}

thread_local! {
    static APP: App = App::default();
}

/// The app has ended or signed out, and only windows of a payment are left.
static ALONE: AtomicBool = AtomicBool::new(false);

fn word(word: Word) -> CString {
    APP.with(|app| app.words.borrow().get(word as usize).cloned().unwrap_or_default())
}

/// The hosts whose pages show here, and what holds their cookies.
pub(super) fn hosts_and_cookies() -> (Vec<String>, Ptr) {
    APP.with(|app| (app.hosts.borrow().clone(), unsafe { (api().webkit_web_context_get_cookie_manager)(app.context.get()) }))
}

/// The place of an address that WebKit gave.
fn place_of(page: &Page, url: &str) -> Place {
    APP.with(|app| {
        let numbered = by_number(url, &app.name.borrow(), app.limits.get().me);
        place(numbered.as_deref().unwrap_or(url), &app.hosts.borrow(), page.payment.get(), app.limits.get())
    })
}

/// The chosen name in `url`, when a server leads there from `began`, the profile of `me`.
fn name_of(began: &str, url: &str, me: model::SteamId) -> Option<String> {
    let mine = format!("steamcommunity.com/profiles/{me}");
    let name = url.strip_prefix("https://steamcommunity.com/id/")?.split(['/', '?', '#']).next()?;
    (below(began.strip_prefix("https://")?, &mine) && !name.is_empty()).then(|| name.to_owned())
}

/// One's own profile with its number, by which the limits know it.
fn by_number(url: &str, name: &str, me: model::SteamId) -> Option<String> {
    let (host, rest) = url.split_once("/id/").filter(|(host, _)| *host == "https://steamcommunity.com")?;
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    (!name.is_empty() && rest[..end].eq_ignore_ascii_case(name)).then(|| format!("{host}/profiles/{me}{}", &rest[end..]))
}

/// The load of `page` is led to `url`: from one's own profile that is its chosen name.
fn led(page: &Page, url: &str) {
    APP.with(|app| {
        if let Some(name) = name_of(&page.began.borrow(), url, app.limits.get().me) {
            app.name.replace(name);
        }
    });
}

/// Whether a payment has led this window to a page that isn't Steam's, or to
/// none yet. Nothing that such a page asks for leaves the window.
fn abroad(page: &Page) -> bool {
    let steams = |url: &str| url.starts_with("https://") && matches!(place_of(page, url), Place::Here | Place::Closed);
    page.payment.get() == Payment::On && !steams(&page.at.borrow())
}

/// One page with its window. It is never freed, so that a late callback finds `closed`.
pub(super) struct Page {
    pub(super) window: Ptr,
    pub(super) view: Ptr,
    title: Ptr,
    back: Ptr,
    forward: Ptr,
    address: Ptr,
    lock: Ptr,
    spinner: Ptr,
    text: Ptr,
    /// The line under the bars, see [`refuse`].
    refusal: Ptr,
    /// Those with a name, in the order of [`name_buttons`].
    buttons: [Ptr; 6],
    /// Shown for a second in place of the address.
    says: Cell<Option<Word>>,
    /// The address of the page that is shown. One that still loads does not count: it may never come.
    pub(super) at: RefCell<String>,
    /// That page came with a valid certificate.
    locked: Cell<bool>,
    payment: Cell<Payment>,
    /// The window whose page opened this one.
    opener: Option<&'static Page>,
    /// The page of the last `LOAD`, until the app knows what became of it.
    pub(super) asked: RefCell<Option<CString>>,
    /// The player did something since an address was last given to the app.
    pub(super) acted: Cell<bool>,
    /// The address that loads was given away already.
    left: Cell<bool>,
    /// The address that loads, until its page is there.
    pub(super) began: RefCell<String>,
    /// What loads next is a [`notice`] of ours, and what is shown now is one.
    next_notice: Cell<Option<Notice>>,
    notice: Cell<Option<Notice>>,
    pub(super) closed: Cell<bool>,
}

#[derive(Clone, Copy, PartialEq)]
enum Notice {
    BadCertificate,
    Crashed,
}

pub(super) fn connect(object: Ptr, signal: &CStr, handler: *const c_void, data: Ptr) {
    unsafe { (api().g_signal_connect_data)(object, signal.as_ptr(), handler, data, std::ptr::null(), 0) };
}

// ---------- the look, with the sizes and colors of Steam's own bars ----------

const CSS: &CStr = c"
#aurora, #aurora box { background: #171d25; }
#aurora decoration { border-radius: 0; }
#aurora button { all: unset; }
#aurora button:focus { outline: 1px solid #fff; outline-offset: -2px; }
#aurora label { font-family: 'Noto Sans', sans-serif; font-size: 11px; color: inherit; }
#aurora-title { min-height: 32px; padding: 0; border: none; box-shadow: none; }
#aurora #aurora-title label { font-size: 12px; color: #8b929a; margin: 0 9px; }
#aurora #aurora-title button { min-width: 32px; min-height: 32px; color: #acb2b8; transition: 150ms; }
#aurora #aurora-title button:hover { background: #3d4450; color: #fff; }
#aurora #aurora-title button.close:hover { background: #e22a27; }
#aurora-bar { padding: 0 4px 5px 9px; border-bottom: 1px solid #202730; }
#aurora #aurora-bar button { min-width: 24px; min-height: 22px; margin-right: 6px; border-radius: 11px; color: #67707b; transition: 150ms; }
#aurora #aurora-bar button:hover { color: #dcdedf; }
#aurora #aurora-bar button:disabled { color: #3d4450; }
#aurora #aurora-bar button.pill { margin: 0; }
#aurora #aurora-bar button.pill:hover { background: #23262e; color: #b8bcbf; }
#aurora #aurora-bar button.address { padding: 0 16px 0 10px; }
#aurora #aurora-bar button.address box { background: none; }
#aurora #aurora-bar button.address label { margin-left: 7px; }
#aurora #aurora-bar button.abroad, #aurora #aurora-bar button.abroad:hover { background: #e5b143; color: #171d25; }
#aurora #aurora-bar button.unsafe, #aurora #aurora-bar button.unsafe:hover { background: none; color: #de3618; }
#aurora #aurora-refusal { background: #3d4450; color: #dcdedf; font-size: 12px; padding: 8px 16px; }
tooltip, tooltip.background { background: #c5c8cc; border: none; border-radius: 2px; }
tooltip label { color: #17181c; font-size: 12px; }
menu { background: #3d4450; border: none; border-radius: 0; padding: 4px 0; }
menu menuitem { color: #dcdedf; min-height: 25px; padding: 4px 18px; }
#aurora menuitem label { font-size: 13px; }
menu menuitem:hover { background: #dcdedf; color: #3d4450; }
menu menuitem:disabled { color: #8b929a; }
menu separator { background: #67707b; min-height: 1px; margin: 0; }
";

/// Steam's client shows its pages without the header of the website, which has
/// the logo, the sign-out and a link to install Steam. The second line is for
/// the pages in the newer style, such as the Market. On a narrow page the header
/// for phones leaves its place empty, which Steam's client is not sent at all.
/// Nor does the store send it the blue bar that offers to open a game in Steam.
/// Only the named hosts get it.
const PAGE_CSS: &CStr = c"
#global_header, .responsive_header, #responsive_page_menu, .banner_open_in_steam { display: none !important; }
header:has(> div > a[href='https://store.steampowered.com/']) { display: none !important; }
.responsive_page_frame { --responsive-menu-floating-height: 0px !important; }
";

/// Steam's player asks for its trailers as `video/mp4; codecs="avc1.640029, mp4a.40.2`,
/// without the closing quote. WebKit refuses that and the trailer never starts.
const CLOSE_QUOTE: &CStr = cr#"(() => {
    if (!window.MediaSource) return;
    const whole = type => /codecs="[^"]*$/.test(type) ? type + '"' : type;
    const supported = MediaSource.isTypeSupported, add = MediaSource.prototype.addSourceBuffer;
    MediaSource.isTypeSupported = function (type) { return supported.call(this, whole(type)); };
    MediaSource.prototype.addSourceBuffer = function (type) { return add.call(this, whole(type)); };
})()"#;

/// Aurora's glyphs on a square of 16, in the CSS color of their button.
#[derive(Clone, Copy)]
enum Glyph {
    Back,
    Forward,
    Reload,
    Lock,
    Minimize,
    Maximize,
    Close,
}

const GLYPHS: [Glyph; 7] = [Glyph::Back, Glyph::Forward, Glyph::Reload, Glyph::Lock, Glyph::Minimize, Glyph::Maximize, Glyph::Close];

unsafe extern "C" fn on_draw(area: Ptr, cr: Ptr, glyph: Ptr) -> c_int {
    let api = api();
    let line = |width: f64, points: &[(f64, f64)]| unsafe {
        (api.cairo_set_line_width)(cr, width);
        (api.cairo_move_to)(cr, points[0].0, points[0].1);
        points[1..].iter().for_each(|p| (api.cairo_line_to)(cr, p.0, p.1));
        (api.cairo_stroke)(cr);
    };
    let bar = |x: f64, y: f64, width: f64, height: f64| unsafe {
        (api.cairo_rectangle)(cr, x, y, width, height);
        (api.cairo_fill)(cr);
    };
    unsafe {
        let style = (api.gtk_widget_get_style_context)(area);
        let mut c = Rgba::default();
        (api.gtk_style_context_get_color)(style, (api.gtk_style_context_get_state)(style), &mut c);
        (api.cairo_set_source_rgba)(cr, c.red, c.green, c.blue, c.alpha);
        let round = 1;
        (api.cairo_set_line_cap)(cr, round);
        (api.cairo_set_line_join)(cr, round);
    }
    match GLYPHS[glyph as usize] {
        Glyph::Back => {
            line(3.0, &[(14.4, 8.0), (2.2, 8.0)]);
            line(3.0, &[(8.0, 1.8), (1.8, 8.0), (8.0, 14.2)]);
        }
        Glyph::Forward => {
            line(3.0, &[(1.6, 8.0), (13.8, 8.0)]);
            line(3.0, &[(8.0, 1.8), (14.2, 8.0), (8.0, 14.2)]);
        }
        Glyph::Reload => unsafe {
            (api.cairo_set_line_width)(cr, 2.0);
            (api.cairo_arc)(cr, 7.8, 8.2, 5.6, 0.3, 5.5);
            (api.cairo_stroke)(cr);
            (api.cairo_move_to)(cr, 14.6, 1.2);
            (api.cairo_line_to)(cr, 14.6, 6.8);
            (api.cairo_line_to)(cr, 9.0, 6.8);
            (api.cairo_fill)(cr);
        },
        Glyph::Lock => unsafe {
            bar(2.0, 7.2, 12.0, 7.4);
            (api.cairo_set_line_width)(cr, 1.8);
            (api.cairo_move_to)(cr, 5.0, 7.6);
            (api.cairo_arc)(cr, 8.0, 5.6, 3.0, std::f64::consts::PI, 0.0);
            (api.cairo_line_to)(cr, 11.0, 7.6);
            (api.cairo_stroke)(cr);
        },
        Glyph::Minimize => bar(1.5, 8.4, 13.0, 1.1),
        Glyph::Maximize => {
            bar(1.0, 2.0, 14.0, 2.7);
            bar(1.0, 13.0, 14.0, 1.0);
            bar(1.0, 2.0, 1.0, 12.0);
            bar(14.0, 2.0, 1.0, 12.0);
        }
        Glyph::Close => {
            line(1.5, &[(2.75, 2.75), (13.25, 13.25)]);
            line(1.5, &[(13.25, 2.75), (2.75, 13.25)]);
        }
    }
    0
}

fn glyph(glyph: Glyph) -> Ptr {
    let (api, center) = (api(), 3);
    let area = unsafe { (api.gtk_drawing_area_new)() };
    unsafe {
        (api.gtk_widget_set_size_request)(area, 16, 16);
        // The button around it is higher and wider.
        (api.gtk_widget_set_halign)(area, center);
        (api.gtk_widget_set_valign)(area, center);
    }
    connect(area, c"draw", on_draw as *const c_void, glyph as usize as Ptr);
    area
}

/// A button of a bar. A click leaves the keyboard with the page.
fn button(bar: Ptr, content: Ptr, class: &CStr) -> Ptr {
    let api = api();
    unsafe {
        let button = (api.gtk_button_new)();
        (api.gtk_widget_set_focus_on_click)(button, 0);
        (api.gtk_container_add)(button, content);
        (api.gtk_style_context_add_class)((api.gtk_widget_get_style_context)(button), class.as_ptr());
        (api.gtk_box_pack_start)(bar, button, 0, 0, 0);
        button
    }
}

/// Give the buttons their names, as the hint and for screen readers.
fn name_buttons(page: &Page) {
    let api = api();
    let names = [Word::Minimize, Word::Maximize, Word::Close, Word::Back, Word::Forward, Word::Reload];
    for (button, name) in page.buttons.into_iter().zip(names.map(word)) {
        unsafe {
            (api.gtk_widget_set_tooltip_text)(button, name.as_ptr());
            (api.atk_object_set_name)((api.gtk_widget_get_accessible)(button), name.as_ptr());
        }
    }
}

// ---------- windows ----------

/// A window with its page. `opener`: the page that opens it, which shares its
/// session with it and can be reached from it.
fn new_page(app: &App, opener: Option<&'static Page>) -> &'static Page {
    let api = api();
    let (row, column) = (0, 1);
    unsafe {
        let window = (api.gtk_window_new)(0);
        (api.gtk_widget_set_name)(window, c"aurora".as_ptr());
        // Steam's own size for a page in a window of its own.
        (api.gtk_window_set_default_size)(window, 1280, 1024);
        (api.gtk_widget_set_size_request)(window, 300, 300);

        let head = (api.gtk_box_new)(row, 0);
        (api.gtk_widget_set_name)(head, c"aurora-title".as_ptr());
        let title = (api.gtk_label_new)(c"Aurora".as_ptr());
        let end = 3;
        (api.gtk_label_set_ellipsize)(title, end);
        (api.gtk_label_set_xalign)(title, 0.0);
        (api.gtk_box_pack_start)(head, title, 1, 1, 0);
        let minimize = button(head, glyph(Glyph::Minimize), c"minimize");
        let maximize = button(head, glyph(Glyph::Maximize), c"maximize");
        let close = button(head, glyph(Glyph::Close), c"close");
        (api.gtk_window_set_titlebar)(window, head);

        let bar = (api.gtk_box_new)(row, 0);
        (api.gtk_widget_set_name)(bar, c"aurora-bar".as_ptr());
        let back = button(bar, glyph(Glyph::Back), c"arrow");
        let forward = button(bar, glyph(Glyph::Forward), c"arrow");
        let reload = button(bar, glyph(Glyph::Reload), c"pill");
        let content = (api.gtk_box_new)(row, 0);
        let (lock, spinner, text) = (glyph(Glyph::Lock), (api.gtk_spinner_new)(), (api.gtk_label_new)(c"".as_ptr()));
        for shown_by_turns in [lock, spinner] {
            (api.gtk_widget_set_no_show_all)(shown_by_turns, 1);
        }
        (api.gtk_widget_set_size_request)(spinner, 16, 16);
        (api.gtk_label_set_ellipsize)(text, end);
        for part in [lock, spinner] {
            (api.gtk_box_pack_start)(content, part, 0, 0, 0);
        }
        (api.gtk_box_pack_start)(content, text, 1, 1, 0);
        let address = (api.gtk_button_new)();
        (api.gtk_widget_set_focus_on_click)(address, 0);
        (api.gtk_container_add)(address, content);
        for class in [c"pill", c"address"] {
            (api.gtk_style_context_add_class)((api.gtk_widget_get_style_context)(address), class.as_ptr());
        }
        let start = 1;
        (api.gtk_widget_set_halign)(address, start);
        (api.gtk_box_pack_start)(bar, address, 1, 1, 0);

        let view = if let Some(opener) = opener {
            // It takes over the settings, the style sheet and the script as well.
            (api.webkit_web_view_new_with_related_view)(opener.view)
        } else {
            let view = hidden::new_view(app.context.get()).unwrap_or_else(|| (api.webkit_web_view_new_with_context)(app.context.get()));
            // Whether a script may do so without a click is up to `on_create`.
            (api.webkit_settings_set_javascript_can_open_windows_automatically)((api.webkit_web_view_get_settings)(view), 1);
            let (top_frame, user) = (1, 0);
            let steams: Vec<CString> = app.hosts.borrow().iter().filter_map(|host| CString::new(format!("https://{host}/*")).ok()).collect();
            let steams: Vec<Str> = steams.iter().map(|s| s.as_ptr()).chain([std::ptr::null()]).collect();
            let content = (api.webkit_web_view_get_user_content_manager)(view);
            let sheet = (api.webkit_user_style_sheet_new)(PAGE_CSS.as_ptr(), top_frame, user, steams.as_ptr(), std::ptr::null());
            (api.webkit_user_content_manager_add_style_sheet)(content, sheet);
            let (all_frames, before_the_page) = (0, 0);
            let script = (api.webkit_user_script_new)(CLOSE_QUOTE.as_ptr(), all_frames, before_the_page, steams.as_ptr(), std::ptr::null());
            (api.webkit_user_content_manager_add_script)(content, script);
            view
        };
        let refusal = (api.gtk_label_new)(c"".as_ptr());
        (api.gtk_widget_set_name)(refusal, c"aurora-refusal".as_ptr());
        (api.gtk_widget_set_no_show_all)(refusal, 1);
        (api.gtk_label_set_xalign)(refusal, 0.0);
        let word_or_char = 2;
        (api.gtk_label_set_line_wrap)(refusal, 1);
        (api.gtk_label_set_line_wrap_mode)(refusal, word_or_char);
        let all = (api.gtk_box_new)(column, 0);
        (api.gtk_box_pack_start)(all, bar, 0, 0, 0);
        (api.gtk_box_pack_start)(all, refusal, 0, 0, 0);
        (api.gtk_box_pack_start)(all, view, 1, 1, 0);
        (api.gtk_container_add)(window, all);

        let [locked, acted, left, closed] = [const { Cell::new(false) }; 4];
        let (says, at, began, payment) = (Cell::new(None), RefCell::default(), RefCell::default(), Cell::new(opener.map_or(Payment::None, |opener| opener.payment.get())));
        let (asked, [next_notice, notice]) = (RefCell::new(None), [const { Cell::new(None) }; 2]);
        let buttons = [minimize, maximize, close, back, forward, reload];
        let page: &'static Page =
            Box::leak(Box::new(Page { window, view, title, back, forward, address, lock, spinner, text, refusal, buttons, says, at, locked, payment, opener, asked, acted, left, began, next_notice, notice, closed }));
        let data = std::ptr::from_ref(page) as Ptr;
        for (object, signal, handler) in [
            (minimize, c"clicked", on_minimize as *const c_void),
            (maximize, c"clicked", on_maximize as *const c_void),
            (close, c"clicked", on_close as *const c_void),
            (back, c"clicked", on_back as *const c_void),
            (forward, c"clicked", on_forward as *const c_void),
            (reload, c"clicked", on_reload as *const c_void),
            (address, c"clicked", on_copy as *const c_void),
            (window, c"key-press-event", on_key as *const c_void),
            (window, c"destroy", on_destroy as *const c_void),
            (window, c"focus-out-event", on_leave as *const c_void),
            (view, c"button-press-event", on_mouse as *const c_void),
            (view, c"touch-event", on_mouse as *const c_void),
            (view, c"decide-policy", on_decide as *const c_void),
            (view, c"create", on_create as *const c_void),
            (view, c"ready-to-show", on_ready as *const c_void),
            (view, c"close", on_close as *const c_void),
            (view, c"load-changed", on_load as *const c_void),
            (view, c"load-failed-with-tls-errors", on_bad_certificate as *const c_void),
            (view, c"web-process-terminated", on_crash as *const c_void),
            (view, c"notify::uri", on_address as *const c_void),
            (view, c"notify::title", on_notify as *const c_void),
            (view, c"notify::is-loading", on_notify as *const c_void),
        ] {
            connect(object, signal, handler, data);
        }
        app.pages.borrow_mut().push(page);
        name_buttons(page);
        refresh(page);
        page
    }
}

/// Bring the bars in line with the page. For a page of another site they say
/// so and name its whole host. Its title does not show: it could be anything.
/// The same goes for a window without a page yet, because the page that opened
/// it can write into it.
fn refresh(page: &Page) {
    let api = api();
    let at = page.at.borrow();
    let abroad = abroad(page);
    let whose = if at.is_empty() { "about:blank" } else { site(&at) };
    let address = CString::new(if abroad { format!("{} {whose}", word(Word::OtherSite).to_string_lossy()) } else { at.clone() }).unwrap_or_default();
    unsafe {
        let title = (api.webkit_web_view_get_title)(page.view);
        let title = if abroad || title.is_null() || *title == 0 { c"Aurora".as_ptr() } else { title };
        (api.gtk_window_set_title)(page.window, title);
        (api.gtk_label_set_text)(page.title, title);
        (api.gtk_label_set_text)(page.text, page.says.get().map(word).unwrap_or(address).as_ptr());
        // Without room for a long host its end stays: that says whose it is.
        let (start, end) = (1, 3);
        (api.gtk_label_set_ellipsize)(page.text, if abroad { start } else { end });
        set_class(page.address, c"abroad", abroad);
        let refused = page.notice.get() == Some(Notice::BadCertificate);
        set_unsafe(page, refused);
        (api.gtk_widget_set_sensitive)(page.back, can_go_back(page) as c_int);
        let forward = (api.webkit_web_view_can_go_forward)(page.view);
        (api.gtk_widget_set_sensitive)(page.forward, forward);
        let loading = (api.webkit_web_view_is_loading)(page.view);
        if loading != 0 { (api.gtk_spinner_start)(page.spinner) } else { (api.gtk_spinner_stop)(page.spinner) }
        (api.gtk_widget_set_visible)(page.spinner, loading);
        (api.gtk_widget_set_visible)(page.lock, (loading == 0 && page.locked.get() && !refused) as c_int);
        drop(at);
        hidden::tell(page, loading != 0, forward != 0, page.locked.get() && !refused);
    }
}

/// The arrow does not lead back to a bank once the payment is over, see [`on_decide`].
pub(super) fn can_go_back(page: &Page) -> bool {
    let api = api();
    let before = unsafe { (api.webkit_back_forward_list_get_back_item)((api.webkit_web_view_get_back_forward_list)(page.view)) };
    let url = if before.is_null() { None } else { uri_to_string(unsafe { (api.webkit_back_forward_list_item_get_uri)(before) }) };
    url.is_some_and(|url| page.payment.get() != Payment::Over || place_of(page, &url) != Place::Elsewhere)
}

fn set_class(widget: Ptr, class: &CStr, on: bool) {
    let api = api();
    unsafe {
        let style = (api.gtk_widget_get_style_context)(widget);
        let change = if on { api.gtk_style_context_add_class } else { api.gtk_style_context_remove_class };
        change(style, class.as_ptr());
    }
}

/// Red, with "Not secure" as its hint, when the certificate is refused.
fn set_unsafe(page: &Page, on: bool) {
    set_class(page.address, c"unsafe", on);
    let hint = word(Word::NotSecure);
    unsafe { (api().gtk_widget_set_tooltip_text)(page.address, if on { hint.as_ptr() } else { std::ptr::null() }) };
}

unsafe fn request_url(request: Ptr) -> Option<String> {
    if request.is_null() { None } else { uri_to_string(unsafe { (api().webkit_uri_request_get_uri)(request) }) }
}

unsafe extern "C" fn on_minimize(_: Ptr, page: &Page) {
    unsafe { (api().gtk_window_iconify)(page.window) };
}

unsafe extern "C" fn on_maximize(_: Ptr, page: &Page) {
    let api = api();
    unsafe { if (api.gtk_window_is_maximized)(page.window) != 0 { (api.gtk_window_unmaximize)(page.window) } else { (api.gtk_window_maximize)(page.window) } };
}

/// Later: WebKit may still be at work with the page that asks for this.
pub(super) unsafe extern "C" fn on_close(_: Ptr, page: &Page) {
    unsafe extern "C" fn close(page: Ptr) -> c_int {
        let page = unsafe { &*page.cast::<Page>() };
        if !page.closed.get() {
            unsafe { (api().gtk_widget_destroy)(page.window) };
        }
        0
    }
    unsafe { (api().g_idle_add)(close, std::ptr::from_ref(page) as Ptr) };
}

unsafe extern "C" fn on_back(_: Ptr, page: &Page) {
    page.acted.set(true);
    if can_go_back(page) {
        unsafe { (api().webkit_web_view_go_back)(page.view) };
    }
}

unsafe extern "C" fn on_forward(_: Ptr, page: &Page) {
    page.acted.set(true);
    unsafe { (api().webkit_web_view_go_forward)(page.view) };
}

pub(super) unsafe extern "C" fn on_reload(_: Ptr, page: &Page) {
    page.acted.set(true);
    unsafe { (api().webkit_web_view_reload)(page.view) };
}

/// Say `what` in the line of the address for a second.
fn say(page: &Page, what: Word) {
    unsafe extern "C" fn done(page: Ptr) -> c_int {
        let page = unsafe { &*page.cast::<Page>() };
        page.says.set(None);
        if !page.closed.get() {
            refresh(page);
        }
        0
    }
    if page.says.replace(Some(what)).is_none() {
        unsafe { (api().g_timeout_add)(1000, done, std::ptr::from_ref(page) as Ptr) };
    }
    refresh(page);
}

/// A click on the address copies it.
unsafe extern "C" fn on_copy(_: Ptr, page: &Page) {
    let api = api();
    let url = CString::new(page.at.borrow().as_str()).unwrap_or_default();
    if !url.is_empty() {
        unsafe { (api.gtk_clipboard_set_text)((api.gtk_clipboard_get_default)((api.gdk_display_get_default)()), url.as_ptr(), -1) };
        say(page, Word::Copied);
    }
}

/// The keys of a browser: F5 or Ctrl+R, Alt with the arrows, Ctrl+W.
pub(super) unsafe extern "C" fn on_key(from: Ptr, event: Ptr, page: &Page) -> c_int {
    page.acted.set(true);
    let (mut key, mut held) = (0, 0);
    unsafe {
        (api().gdk_event_get_keyval)(event, &mut key);
        (api().gdk_event_get_state)(event, &mut held);
    }
    let (ctrl, alt) = (held & 4 != 0, held & 8 != 0);
    match key {
        0xffc2 => unsafe { on_reload(from, page) },
        0x52 | 0x72 if ctrl => unsafe { on_reload(from, page) },
        0xff51 if alt => unsafe { on_back(from, page) },
        0xff53 if alt => unsafe { on_forward(from, page) },
        0x57 | 0x77 if ctrl && !hidden::is(page) => unsafe { on_close(from, page) },
        _ => return 0,
    }
    1
}

/// The two buttons at the side of a mouse. The page gets every other press and touch.
unsafe extern "C" fn on_mouse(from: Ptr, event: Ptr, page: &Page) -> c_int {
    page.acted.set(true);
    let mut button = 0;
    unsafe { (api().gdk_event_get_button)(event, &mut button) };
    match button {
        8 => unsafe { on_back(from, page) },
        9 => unsafe { on_forward(from, page) },
        _ => return 0,
    }
    1
}

unsafe extern "C" fn on_destroy(_: Ptr, page: &Page) {
    page.closed.set(true);
    settle(page, "SHOWN");
    maybe_paid(page);
    APP.with(|app| {
        if app.main.get().is_some_and(|main| std::ptr::eq(main, page)) {
            app.main.set(None);
        }
        app.pages.borrow_mut().retain(|open| !std::ptr::eq(*open, page));
        if app.pages.borrow().is_empty() {
            unsafe { (api().gtk_main_quit)() };
        }
    });
}

/// The receipt of Steam's checkout comes without a new address. So the app is
/// also told when the player turns to another window.
unsafe extern "C" fn on_leave(_: Ptr, _: Ptr, page: &Page) -> c_int {
    maybe_paid(page);
    0
}

fn maybe_paid(page: &Page) {
    if page.payment.get() == Payment::On {
        emit("PAYMENT");
    }
}

unsafe extern "C" fn on_notify(_: Ptr, _: Ptr, page: &Page) {
    refresh(page);
}

/// A page may change its address without a load, but only within its site.
/// Any other new address is one that still loads, see [`Page::at`].
unsafe extern "C" fn on_address(view: Ptr, _: Ptr, page: &Page) {
    /// A script has gone to a closed address without a load: back to the page before it.
    /// Only after a click or a key. A page that does so by itself would load for ever.
    unsafe extern "C" fn closed(page: Ptr) -> c_int {
        let (api, page) = (api(), unsafe { &*page.cast::<Page>() });
        if !page.closed.get() && page.acted.get() && unsafe { (api.webkit_web_view_is_loading)(page.view) } == 0 {
            let there = uri_to_string(unsafe { (api.webkit_web_view_get_uri)(page.view) }).filter(|url| place_of(page, url) == Place::Closed);
            let at = CString::new(page.at.borrow().as_str());
            if let (Some(url), Ok(at)) = (there, at) {
                give(page, &url);
                unsafe { (api.webkit_web_view_load_uri)(page.view, at.as_ptr()) };
            }
        }
        0
    }
    if let Some(url) = uri_to_string(unsafe { (api().webkit_web_view_get_uri)(view) }).filter(|url| site(url) == site(&page.at.borrow())) {
        if place_of(page, &url) == Place::Closed {
            // Most of the time it is one that loads, which `on_load` stops in a moment.
            unsafe { (api().g_idle_add)(closed, std::ptr::from_ref(page) as Ptr) };
        } else {
            page.at.replace(url);
        }
    }
    refresh(page);
}

/// A window that a page opens. It is shown once its size is known. The click
/// that opened it goes along: it may lead to an address for the app.
///
/// Without a click only Steam's page of a payment gets one, or a frame in it:
/// it opens the window for the bank when the server has answered, seconds later.
unsafe extern "C" fn on_create(_: Ptr, action: Ptr, opener: &'static Page) -> Ptr {
    let clicked = unsafe { (api().webkit_navigation_action_is_user_gesture)(action) } != 0;
    if !clicked && (opener.payment.get() != Payment::On || abroad(opener)) {
        return std::ptr::null_mut();
    }
    let page = APP.with(|app| new_page(app, Some(opener)));
    page.acted.set(clicked && opener.acted.take());
    page.view
}

unsafe extern "C" fn on_ready(view: Ptr, page: &Page) {
    let api = api();
    let mut area = [0; 4];
    unsafe {
        (api.webkit_window_properties_get_geometry)((api.webkit_web_view_get_window_properties)(view), &mut area);
        if area[2] > 0 && area[3] > 0 {
            let bars = 60;
            (api.gtk_window_set_default_size)(page.window, area[2], area[3] + bars);
        }
        (api.gtk_widget_show_all)(page.window);
        (api.gtk_widget_grab_focus)(view);
    }
}

// ---------- where pages may go ----------

/// Tell the app, once, what became of the page that it asked for.
pub(super) fn settle(page: &Page, how: &str) {
    if let Some(url) = page.asked.take() {
        emit(&format!("{how} {}", url.to_string_lossy()));
    }
}

/// The page that is shown now, or null.
fn shown(page: &Page) -> Ptr {
    let api = api();
    unsafe { (api.webkit_back_forward_list_get_current_item)((api.webkit_web_view_get_back_forward_list)(page.view)) }
}

/// The window does not follow an address. One that has not shown anything yet
/// would stay empty.
fn stay(page: &Page) {
    settle(page, "SHOWN");
    if shown(page).is_null() {
        unsafe { on_close(page.view, page) };
    }
}

/// Give an address to the app, which opens it or refuses it. Only one for each
/// click or key: a script must not fill the desktop with windows of the browser.
fn give(page: &Page, url: &str) {
    if page.acted.take() {
        emit(&format!("LINK {url}"));
    }
    stay(page);
}

/// Do not follow an address in a payment, and do not tell the app about it. The
/// window stays, even with nothing in it yet, and says so until another page
/// comes: the player may be waiting for this one.
fn refuse(page: &Page, url: &str) {
    let text = CString::new(word(Word::Refused).to_string_lossy().replace("{site}", refused(url))).unwrap_or_default();
    unsafe {
        (api().gtk_label_set_text)(page.refusal, text.as_ptr());
        (api().gtk_widget_set_visible)(page.refusal, 1);
    }
    settle(page, "SHOWN");
}

/// Whether an address belongs to a payment in this window: one of another site, or
/// anything that a page of another site asks for.
fn of_payment(page: &Page, url: &str) -> bool {
    abroad(page) || matches!(place_of(page, url), Place::ForPayment | Place::Unprotected)
}

/// A file or an address that this window cannot show.
fn give_or_refuse(page: &Page, url: &str) {
    if of_payment(page, url) { refuse(page, url) } else { give(page, url) }
}

/// Go to `url`, which this window does not show as it is.
fn leave(page: &Page, url: &str) {
    match place_of(page, url) {
        Place::Secure(url) => {
            if let Ok(url) = CString::new(url) {
                unsafe { (api().webkit_web_view_load_uri)(page.view, url.as_ptr()) };
            }
        }
        _ => give_or_refuse(page, url),
    }
}

/// Decide about an address: before WebKit asks for it, and again when the
/// answer comes. Only then does WebKit say whether a script or a form meant
/// the whole page or a frame in it, such as a video or the check of a payment
/// card. So the other site gets such a request, without anything of Steam's,
/// and the browser opens its address a second time, without the data of a form.
/// In a payment no such request goes to the browser, so its forms arrive once and whole.
unsafe extern "C" fn on_decide(_: Ptr, decision: Ptr, kind: c_int, page: &Page) -> c_int {
    let (navigation, new_window) = (0, 1);
    let api = api();
    let ignore = || {
        unsafe { (api.webkit_policy_decision_ignore)(decision) };
        1
    };
    if kind != navigation && kind != new_window {
        let whole = unsafe { (api.webkit_response_policy_decision_is_main_frame_main_resource)(decision) } != 0;
        let Some(url) = unsafe { request_url((api.webkit_response_policy_decision_get_request)(decision)) }.filter(|_| whole) else { return 0 };
        if !matches!(place_of(page, &url), Place::Here | Place::ForPayment) {
            if !page.left.replace(false) {
                leave(page, &url);
            }
            return ignore();
        }
        if unsafe { (api.webkit_response_policy_decision_is_mime_type_supported)(decision) } == 0 {
            give_or_refuse(page, &url); // A file.
            return ignore();
        }
        return 0;
    }
    let action = unsafe { (api.webkit_navigation_policy_decision_get_navigation_action)(decision) };
    let Some(url) = (unsafe { request_url((api.webkit_navigation_action_get_request)(action)) }) else { return 0 };
    let clicked = unsafe { (api.webkit_navigation_action_is_user_gesture)(action) } != 0;
    let way = unsafe { (api.webkit_navigation_action_get_navigation_type)(action) };
    let (link, form, history, form_again) = (0, 1, 2, 4);
    let in_payment = page.payment.get() == Payment::On;
    let redirect = unsafe { (api.webkit_navigation_action_is_redirect)(action) } != 0;
    if redirect {
        led(page, &url);
    }
    // Steam opens the ways to pay by script or with a form, so this link is none of them.
    // shortcut: a link in a frame of PayPal goes the same way. WebKit does not say where a click was.
    if in_payment && !abroad(page) && of_payment(page, &url) && clicked && way == link && kind == new_window {
        give(page, &url);
        return ignore();
    }
    // A link that is to open beside this page: the app does so.
    let (middle, ctrl) = (2, 4);
    let beside = || unsafe { (api.webkit_navigation_action_get_mouse_button)(action) == middle || (api.webkit_navigation_action_get_modifiers)(action) & ctrl != 0 };
    if way == link && hidden::is(page) && matches!(place_of(page, &url), Place::Here | Place::Secure(_)) && beside() {
        if page.acted.take() {
            emit(&format!("TAB {url}"));
        }
        return ignore();
    }
    match place_of(page, &url) {
        // Reload and the arrows would send the form of a payment a second time.
        Place::Here | Place::ForPayment if way == form_again && in_payment => ignore(),
        Place::Here | Place::ForPayment => 0,
        Place::Secure(_) if kind == new_window => 0,
        Place::Unprotected => {
            refuse(page, &url);
            ignore()
        }
        // No way back to the bank: the browser would open its page a second time.
        Place::Elsewhere if [history, form_again].contains(&way) && page.payment.get() == Payment::Over => ignore(),
        place @ (Place::Secure(_) | Place::Elsewhere | Place::Closed) => {
            // Without a click a script has followed the link, maybe only in its own frame.
            // A closed page must not even get a form, nor a request from a window that is
            // still empty.
            let closed = place == Place::Closed && (clicked && way == form || shown(page).is_null());
            if clicked && (way == link || kind == new_window) || closed {
                leave(page, &url);
                return ignore();
            }
            if kind == new_window { ignore() } else { 0 }
        }
        Place::OtherProtocol => {
            // A page cannot start a game by itself. But a click may have opened
            // the window or asked for the page, and Steam then sent it on.
            let nothing_yet = page.asked.borrow().is_some() || shown(page).is_null();
            // In a payment it may be another site that sends it on.
            if in_payment && (redirect || abroad(page)) {
                refuse(page, &url);
            } else if clicked || nothing_yet && redirect {
                give(page, &url);
            } else {
                stay(page);
            }
            ignore()
        }
    }
}

/// Only for the whole page, never for a frame. WebKit names the new address
/// this early for what the app asked for, and where that was redirected to.
unsafe extern "C" fn on_load(view: Ptr, event: c_int, page: &Page) {
    let (started, redirected, committed) = (0, 1, 2);
    if event == started || event == redirected {
        page.notice.set(page.next_notice.take());
        let url = uri_to_string(unsafe { (api().webkit_web_view_get_uri)(view) });
        if event == redirected {
            led(page, url.as_deref().unwrap_or_default());
        }
        let from = page.began.replace(url.clone().unwrap_or_default());
        if event == redirected {
            hidden::led(page, &from);
        }
        let url = url.filter(|url| !matches!(place_of(page, url), Place::Here | Place::ForPayment));
        page.left.set(url.is_some());
        if let Some(url) = url {
            unsafe { (api().webkit_web_view_stop_loading)(view) };
            leave(page, &url);
        }
    } else if event == committed {
        page.began.take();
        settle(page, "SHOWN");
        unsafe { (api().gtk_widget_set_visible)(page.refusal, 0) };
        arrive(page);
    }
    refresh(page);
    if event == committed {
        hidden::arrived(page);
    }
}

/// Another page is shown now: whose it is, and what that means for a payment.
fn arrive(page: &Page) {
    let (api, mut certificate, mut errors) = (api(), std::ptr::null_mut(), 0);
    let url = uri_to_string(unsafe { (api.webkit_web_view_get_uri)(page.view) }).unwrap_or_default();
    let before = page.payment.get();
    let was_abroad = abroad(page) && !page.at.borrow().is_empty();
    if page.notice.get().is_none() {
        page.payment.set(APP.with(|app| before.after(&url, &app.hosts.borrow(), &app.paying.borrow())));
    }
    page.at.replace(url);
    page.locked.set(unsafe { (api.webkit_web_view_get_tls_info)(page.view, &mut certificate, &mut errors) } != 0 && errors == 0);
    if before == Payment::On && (page.payment.get() == Payment::Over || was_abroad && !abroad(page)) {
        emit("PAYMENT");
    }
    if ALONE.load(Relaxed) && page.payment.get() != Payment::On {
        unsafe { on_close(page.view, page) };
    }
}

/// Say in place of the page at `url` why it is not there. Reload tries it again.
fn show_notice(page: &Page, notice: Notice, url: Str) {
    let words = match notice {
        Notice::BadCertificate => [Word::NotSecure, Word::BadCertificate],
        Notice::Crashed => [Word::Crashed, Word::ReloadIt],
    };
    let [title, why] = words.map(|text| word(text).to_string_lossy().into_owned());
    let html = format!("<title>{title}</title><body style='background:#1b2838;color:#c7d5e0;font:16px sans-serif;margin:48px'><h2>{title}</h2><p>{why}</p>");
    if let Ok(html) = CString::new(html) {
        page.next_notice.set(Some(notice));
        unsafe { (api().webkit_web_view_load_alternate_html)(page.view, html.as_ptr(), url, std::ptr::null()) };
    }
}

/// What shows is a [`notice`] of ours.
pub(super) fn is_notice(page: &Page) -> bool {
    page.notice.get().is_some()
}

/// WebKit has refused the page, and there is no way around it.
unsafe extern "C" fn on_bad_certificate(_: Ptr, url: Str, _: Ptr, _: c_int, page: &Page) -> c_int {
    show_notice(page, Notice::BadCertificate, url);
    1
}

/// The process that draws the page has ended. Where it cannot even show that,
/// or never showed the page the app asked for, the window is of no use.
unsafe extern "C" fn on_crash(view: Ptr, _why: c_int, page: &Page) {
    if hidden::crashed(page) {
        return;
    }
    let last = shown(page);
    if page.asked.borrow().is_some() || page.notice.get() == Some(Notice::Crashed) || last.is_null() {
        settle(page, "FAILED");
        return unsafe { on_close(view, page) };
    }
    show_notice(page, Notice::Crashed, unsafe { (api().webkit_back_forward_list_item_get_uri)(last) });
}

/// The browser of the desktop downloads files.
unsafe extern "C" fn on_download(_: Ptr, download: Ptr, _: Ptr) {
    let api = api();
    unsafe {
        let view = (api.webkit_download_get_web_view)(download);
        let page = APP.with(|app| app.pages.borrow().iter().copied().find(|page| page.view == view));
        if let Some((page, url)) = page.zip(request_url((api.webkit_download_get_request)(download))) {
            give_or_refuse(page, &url);
        }
        (api.webkit_download_cancel)(download);
    }
}

// ---------- what the app says ----------

unsafe extern "C" fn on_cookie_kept(_: Ptr, _: Ptr, _: Ptr) {
    APP.with(|app| {
        app.cookies.set(app.cookies.get() - 1);
        show_waiting(app);
    });
}

/// Whether a window that `page` opened, or one that such a window opened, has a payment in it.
fn waits_for_window(app: &App, page: &Page) -> bool {
    let from_here = |open: &&Page| std::iter::successors(open.opener, |by| by.opener).any(|by| std::ptr::eq(by, page));
    app.pages.borrow().iter().copied().filter(from_here).any(|open| open.payment.get() == Payment::On)
}

/// Whether a payment is past the cart and the choice of an amount. Those are on
/// the store's host, and what follows them has a host of its own.
fn under_way(app: &App, page: &Page) -> bool {
    let whole_host = |at: &str| app.paying.borrow().iter().any(|paying| paying == site(at));
    page.payment.get() == Payment::On && (abroad(page) || whole_host(&page.at.borrow()) || waits_for_window(app, page))
}

fn show_waiting(app: &App) {
    if app.cookies.get() > 0 {
        return;
    }
    let Some(url) = app.waiting.take() else { return };
    let to_pay = url.to_str().is_ok_and(|url| Payment::None.after(url, &[], &app.paying.borrow()) == Payment::On);
    // A window with a payment is left alone, unless this asks for Steam's page for it again.
    // Not while PayPal or a bank has a window of that page: it brings the answer there.
    let open = app.main.get().filter(|page| page.payment.get() != Payment::On || to_pay && !abroad(page) && !waits_for_window(app, page));
    let page = open.unwrap_or_else(|| new_page(app, None));
    app.main.set(Some(page));
    page.acted.set(true);
    let api = api();
    unsafe {
        // The desktop puts a new window in front, but not every desktop an old one.
        if let Some(title) = open.filter(|_| !hidden::is(page)).and_then(|_| uri_to_string((api.gtk_window_get_title)(page.window))) {
            emit(&format!("FRONT {title}"));
        }
        if open.is_none() {
            page.at.replace(url.to_string_lossy().into_owned());
        }
        page.asked.replace(Some(url.clone()));
        if open.is_none() {
            hidden::take(page);
        }
        (api.webkit_web_view_load_uri)(page.view, url.as_ptr());
        if hidden::is(page) {
            return;
        }
        (api.gtk_widget_show_all)(page.window);
        (api.gtk_widget_grab_focus)(page.view);
        (api.gtk_window_present)(page.window);
    }
}

unsafe extern "C" fn on_line(line: Ptr) -> c_int {
    let (api, line) = (api(), unsafe { Box::from_raw(line.cast::<Line>()) });
    APP.with(|app| match *line {
        Line::Host(host) => app.hosts.borrow_mut().push(host),
        Line::Paying(page) => app.paying.borrow_mut().push(page),
        Line::Limits(limits) => app.limits.set(limits),
        Line::Cookie { host, name, value } if app.hosts.borrow().contains(&host) => {
            // A bank can send the player back with a form. A cookie that is `Lax` does not
            // come along then, so the hosts with a payment have their cookies as Steam sets them.
            let (none, lax) = (0, 1);
            let same_site = if takes_payments(&host, &app.paying.borrow()) { none } else { lax };
            let Ok(host) = CString::new(host) else { return };
            unsafe {
                // No dot before the host: subdomains do not get it. It lasts as long as this process.
                let cookie = (api.soup_cookie_new)(name.as_ptr(), value.as_ptr(), host.as_ptr(), c"/".as_ptr(), -1);
                (api.soup_cookie_set_secure)(cookie, 1);
                // The scripts of Steam's pages read their session id, and nothing else of these.
                (api.soup_cookie_set_http_only)(cookie, (name.as_c_str() == c"steamLoginSecure") as c_int);
                (api.soup_cookie_set_same_site_policy)(cookie, same_site);
                app.cookies.set(app.cookies.get() + 1);
                (api.webkit_cookie_manager_add_cookie)((api.webkit_web_context_get_cookie_manager)(app.context.get()), cookie, std::ptr::null_mut(), on_cookie_kept, std::ptr::null_mut());
                (api.soup_cookie_free)(cookie);
            }
        }
        Line::Cookie { .. } => {}
        Line::Languages(languages) => {
            let list: Vec<Str> = languages.iter().map(|l| l.as_ptr()).chain([std::ptr::null()]).collect();
            unsafe { (api.webkit_web_context_set_preferred_languages)(app.context.get(), list.as_ptr()) };
        }
        Line::Words(words) => {
            *app.words.borrow_mut() = words;
            app.pages.borrow().iter().for_each(|page| name_buttons(page));
        }
        Line::Load(url) => {
            *app.waiting.borrow_mut() = Some(url);
            show_waiting(app);
        }
        Line::Hidden(line) => hidden::on_line(line),
        Line::Close => {
            let (stay, close): (Vec<_>, Vec<_>) = app.pages.borrow().iter().copied().partition(|page| under_way(app, page));
            if stay.is_empty() {
                return unsafe { (api.gtk_main_quit)() };
            }
            ALONE.store(true, Relaxed);
            close.iter().for_each(|page| unsafe { (api.gtk_widget_destroy)(page.window) });
        }
    });
    0
}

/// A crash must not leave the session in a core file. The processes of WebKit inherit this.
fn forbid_core_files() {
    unsafe extern "C" {
        fn setrlimit(resource: c_int, limit: *const [c_ulong; 2]) -> c_int;
    }
    const RLIMIT_CORE: c_int = 4;
    unsafe { setrlimit(RLIMIT_CORE, &[0, 0]) };
}

/// NVIDIA's decoders do not start in WebKit's sandbox, but GStreamer still chooses
/// them, and with this driver the pictures of the others stay black on their way
/// through OpenGL (WebKitGTK 2.54.5, driver 620). With both turned off videos play.
/// Before WebKit loads, and while no other thread could read the environment.
fn decode_without_nvidia() {
    if !std::path::Path::new("/dev/nvidiactl").exists() {
        return;
    }
    let ranks = "nvav1dec:NONE,nvh264dec:NONE,nvh265dec:NONE,nvvp8dec:NONE,nvvp9dec:NONE";
    let own = std::env::var("GST_PLUGIN_FEATURE_RANK").map(|own| format!(",{own}")).unwrap_or_default();
    unsafe {
        std::env::set_var("GST_PLUGIN_FEATURE_RANK", format!("{ranks}{own}"));
        std::env::set_var("WEBKIT_GST_DISABLE_GL_SINK", "1");
    }
}

/// End this process at once.
fn end() -> ! {
    unsafe extern "C" {
        fn _exit(status: c_int) -> !;
    }
    emit("CLOSED");
    unsafe { _exit(0) }
}

/// Runs until the last window is closed or the app closes its end of the pipe.
/// After that only the windows of a payment that is under way stay. With
/// `pixels` the first page is drawn into that file, see `hidden.rs`.
pub fn run(pixels: Option<File>) {
    forbid_core_files();
    decode_without_nvidia();
    if pixels.is_some() {
        // Without it WebKit asks the offscreen window for OpenGL, and ends this process.
        // Nothing else runs yet that could read the environment.
        unsafe { std::env::set_var("WEBKIT_DMABUF_RENDERER_FORCE_SHM", "1") };
    }
    let Some(api) = Api::load() else { return };
    let api = API.get_or_init(|| api);
    unsafe {
        // The name of Aurora's own windows: the desktop gives this one the same icon.
        (api.g_set_prgname)(c"SteamInRust".as_ptr());
        if (api.gtk_init_check)(&mut 0, &mut std::ptr::null_mut()) == 0 {
            return;
        }
        if pixels.is_some_and(|pixels| !hidden::begin(pixels)) {
            return emit("UNSEEN this WebKitGTK does not have all that is needed");
        }
        let css = (api.gtk_css_provider_new)();
        (api.gtk_css_provider_load_from_data)(css, CSS.as_ptr(), -1, std::ptr::null_mut());
        let above_the_theme = 600;
        (api.gtk_style_context_add_provider_for_screen)((api.gdk_screen_get_default)(), css, above_the_theme);

        let context = hidden::new_context().unwrap_or_else(|| (api.webkit_web_context_new_ephemeral)());
        // The process that draws the pages, with frames of other sites in them, cannot
        // read the player's files. Where that is impossible WebKit ends this process,
        // and the app goes on with the browser.
        (api.webkit_web_context_set_sandbox_enabled)(context, 1);
        let fail = 1;
        (api.webkit_website_data_manager_set_tls_errors_policy)((api.webkit_web_context_get_website_data_manager)(context), fail);
        connect(context, c"download-started", on_download as *const c_void, std::ptr::null_mut());
        APP.with(|app| app.context.set(context));
    }
    std::thread::spawn(|| {
        let lines = std::io::stdin().lock().lines().map_while(Result::ok);
        for line in lines.filter_map(|l| parse(&l)).take_while(|l| !matches!(l, Line::Close)).chain([Line::Close]) {
            unsafe { (api.g_idle_add)(on_line, Box::into_raw(Box::new(line)).cast()) };
        }
        // The dialog for printing runs a loop of its own, which `gtk_main_quit` does not end.
        std::thread::sleep(std::time::Duration::from_secs(1));
        if !ALONE.load(Relaxed) {
            end();
        }
    });
    unsafe { (api.gtk_main)() };
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hosts() -> Vec<String> {
        ["steamcommunity.com", "store.steampowered.com", "checkout.steampowered.com"].map(String::from).into()
    }

    #[test]
    fn only_https_pages_of_named_hosts_stay_here() {
        for payment in [Payment::None, Payment::Over] {
            let at = |url: &str| place(url, &hosts(), payment, Limits::default());
            for here in ["https://steamcommunity.com", "https://steamcommunity.com/market/", "https://store.steampowered.com?x=1", "https://store.steampowered.com/cart/", "https://checkout.steampowered.com/checkout/", "about:blank", "blob:https://steamcommunity.com/1"] {
                assert_eq!(at(here), Place::Here, "{here}");
            }
            assert_eq!(at("http://steamcommunity.com/market/"), Place::Secure("https://steamcommunity.com/market/".into()));
            for elsewhere in OTHER_SITES.into_iter().chain(["http://example.com/"]) {
                assert_eq!(at(elsewhere), Place::Elsewhere, "{elsewhere}");
            }
            for other in ["steam://run/440", "mailto:a@example.com", "file:///etc/passwd", "javascript:alert(1)"] {
                assert_eq!(at(other), Place::OtherProtocol, "{other}");
            }
        }
    }

    /// Links, redirects, new windows and steps of the history all ask for the place of
    /// their address.
    #[test]
    fn a_closed_part_of_steam_goes_back_to_the_app() {
        use model::parental::{Feature, Parental, Settings};
        // As a child has it: the profile and the news are open.
        let settings = Settings { features: Feature::Profile.bit() | Feature::News.bit(), ..Default::default() };
        let limits = Limits { closed: Parental { settings: Some(settings.into()), ..Default::default() }.closed(0), me: 5 };
        let hosts: Vec<String> = hosts().into_iter().chain(["login.steampowered.com".into()]).collect();
        for payment in [Payment::None, Payment::On, Payment::Over] {
            let at = |url: &str| place(url, &hosts, payment, limits);
            for closed in [
                "https://store.steampowered.com/", "http://store.steampowered.com/app/620/", "https://store.steampowered.com/search/?term=x", "https://store.steampowered.com/cart/",
                "https://checkout.steampowered.com/checkout/", "https://steamcommunity.com/market/", "https://steamcommunity.com/profiles/6/", "https://steamcommunity.com/linkfilter/?u=https%3A%2F%2Fexample.com",
            ] {
                assert_eq!(at(closed), Place::Closed, "{closed}");
            }
            for open in ["https://store.steampowered.com/news/app/620", "https://steamcommunity.com/profiles/5/", "https://steamcommunity.com/linkfilter/?url=https://store.steampowered.com/", "https://login.steampowered.com/jwt/refresh?redir=x", "about:blank"] {
                assert_eq!(at(open), Place::Here, "{open}");
            }
        }
        // One's own profile has a second address, which the server tells.
        let name = |began: &str, url: &str| name_of(&format!("https://steamcommunity.com/{began}"), &format!("https://steamcommunity.com/{url}"), 5);
        assert_eq!([name("profiles/5/", "id/Ada/"), name("profiles/5", "id/Ada?l=french")], [Some("Ada".to_owned()), Some("Ada".to_owned())]);
        assert_eq!([name("profiles/55/", "id/Bo/"), name("id/Bo/", "id/Ada/"), name("profiles/5/", "profiles/5/home/"), name("profiles/5/", "id/")], [None, None, None, None]);
        assert_eq!(by_number("https://steamcommunity.com/id/ada/edit/info", "Ada", 5).as_deref(), Some("https://steamcommunity.com/profiles/5/edit/info"));
        for (url, name) in [("https://steamcommunity.com/id/ada2/", "Ada"), ("https://steamcommunity.com/id/ada/", ""), ("https://example.com/id/ada/", "Ada"), ("https://steamcommunity.com/groups/x/id/ada/", "Ada")] {
            assert_eq!(by_number(url, name, 5), None, "{url}");
        }
        // Another site stays what it is, here and in a payment.
        assert_eq!((place("https://example.com/", &hosts, Payment::None, limits), place("https://bank.example/", &hosts, Payment::On, limits)), (Place::Elsewhere, Place::ForPayment));
    }

    const OTHER_SITES: [&str; 7] = [
        "https://steamcommunity.com.evil.example/",
        "https://evil.steamcommunity.com/",
        "https://steamcommunity.com@evil.example/",
        "https://user@steamcommunity.com/",
        "https://steamcommunity.com:8443/",
        "https://steamcommunlty.com/",
        "https://bank.example/3ds?for=https://store.steampowered.com/cart/",
    ];

    #[test]
    fn a_payment_may_lead_to_any_other_site_but_only_over_https() {
        let at = |url: &str| place(url, &hosts(), Payment::On, Limits::default());
        for other in OTHER_SITES {
            assert_eq!(at(other), Place::ForPayment, "{other}");
        }
        assert_eq!(at("http://bank.example/"), Place::Unprotected);
        assert_eq!(at("https://checkout.steampowered.com/"), Place::Here);
        assert_eq!(at("http://store.steampowered.com/"), Place::Secure("https://store.steampowered.com/".into()));
        for other in ["steam://run/440", "file:///etc/passwd"] {
            assert_eq!(at(other), Place::OtherProtocol, "{other}");
        }
    }

    #[test]
    fn a_payment_begins_and_ends_on_pages_of_steam() {
        use Payment::*;
        let paying = ["store.steampowered.com/cart", "store.steampowered.com/steamaccount/addfunds", "checkout.steampowered.com"].map(String::from);
        let after = |payment: Payment, url: &str| payment.after(url, &hosts(), &paying);
        for page in ["https://store.steampowered.com/cart", "https://store.steampowered.com/cart/?snr=1", "https://store.steampowered.com/cart?l=french", "https://store.steampowered.com/steamaccount/addfunds", "https://checkout.steampowered.com/checkout/"] {
            for before in [None, On, Over] {
                assert_eq!(after(before, page), On, "{page}");
            }
        }
        assert_eq!(hosts().iter().map(|host| takes_payments(host, &paying)).collect::<Vec<_>>(), [false, true, true]);
        for page in ["https://store.steampowered.com/", "https://store.steampowered.com/cartoons", "https://steamcommunity.com/cart"] {
            assert_eq!([None, On, Over].map(|before| after(before, page)), [None, Over, Over], "{page}");
        }
        // Another site begins nothing and ends nothing, whatever it is called.
        for page in ["https://bank.example/", "https://checkout.steampowered.com.example/", "https://checkout.steampowered.com:8443/", "https://bank.example/https://store.steampowered.com/cart", "http://store.steampowered.com/cart", "about:blank"] {
            for before in [None, On, Over] {
                assert_eq!(after(before, page), before, "{page}");
            }
        }
    }

    #[test]
    fn the_line_names_the_whole_host() {
        for (url, name) in [
            ("https://bank.example/3ds?to=https://store.steampowered.com/", "bank.example"),
            ("https://checkout.steampowered.com.example/checkout/", "checkout.steampowered.com.example"),
            ("https://store.steampowered.com@evil.example/", "evil.example"),
            ("https://store.steampowered.com:8443/", "store.steampowered.com:8443"),
            ("https://bank.example?@store.steampowered.com", "bank.example"),
            ("about:blank", "about:blank"),
            ("blob:https://bank.example/1", "blob:https://bank.example/1"),
        ] {
            assert_eq!(site(url), name);
        }
    }

    #[test]
    fn a_refusal_names_the_host_or_the_program() {
        for (url, name) in [
            ("http://pay.example/step?token=1", "pay.example"),
            ("https://bank.example:8443/voucher.zip", "bank.example:8443"),
            ("http://store.steampowered.com@bank.example/", "bank.example"),
            ("steam://run/440", "steam:"),
            ("mailto:someone@example.com", "mailto:"),
        ] {
            assert_eq!(refused(url), name);
        }
    }

    #[test]
    fn reads_the_lines_of_the_app() {
        assert!(matches!(parse("HOST steamcommunity.com"), Some(Line::Host(h)) if h == "steamcommunity.com"));
        assert!(matches!(parse("PAYING store.steampowered.com/cart"), Some(Line::Paying(p)) if p == "store.steampowered.com/cart"));
        assert!(matches!(parse("COOKIE steamcommunity.com sessionid ab cd"), Some(Line::Cookie { host, name, value })
            if host == "steamcommunity.com" && name.as_c_str() == c"sessionid" && value.as_c_str() == c"ab cd"));
        assert!(matches!(parse("LIMITS 34814 76561198000000001"), Some(Line::Limits(Limits { closed: 34814, me: 76561198000000001 }))));
        assert!(matches!(parse("WORDS Back\tGo on"), Some(Line::Words(w)) if w.len() == 2 && w[1].as_c_str() == c"Go on"));
        assert!(matches!(parse("LOAD https://steamcommunity.com/"), Some(Line::Load(_))));
        assert!(matches!(parse("CLOSE"), Some(Line::Close)));
        for bad in ["", "LOAD ", "LOAD", "HOST ", "PAYING ", "LIMITS 5", "LIMITS x 5", "COOKIE steamcommunity.com sessionid", "SIZE 1 2", "LOAD a\0b"] {
            assert!(parse(bad).is_none(), "{bad}");
        }
    }
}
