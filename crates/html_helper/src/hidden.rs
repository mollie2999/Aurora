//! A page without a window of its own: the app draws it inside its main window.
//!
//! It is a [`Page`] like the ones in windows, with the same hosts, cookies and
//! rules. Its window is made as well, but never shown. The web view goes from
//! there into an offscreen window of GTK, and the app gets the pixels.
//!
//! WebKit takes a view in an offscreen window for one that nobody sees: its
//! scripts get no frames and its videos do not start. It finds that out when the
//! view moves to another window, so [`on_hierarchy`] keeps the second move from
//! it. This is no promised interface of WebKitGTK (tried with 2.54.5). When the
//! page stays unseen all the same, `UNSEEN` says so and the app opens a window.
//!
//! The pixels go through a file in memory that the app has made. It holds one
//! rectangle, RGBA and without gaps. The next one is written after `TAKEN`, so
//! nothing is copied while the app does not draw. WebKit draws pages with
//! anything in motion again and again, also what looks the same as before, so
//! it has to wait when that goes on, see [`on_damage`].
//!
//! The app has one history for its own pages and those of the website. It hears
//! with `STEP` that a page has come after another one, and goes back with `GO`.
//!
//! The lines come on top of those in `pages.rs`. Places are pixels of the page.
//! `held` has the bits of GDK for the keys and buttons that are down. In a text,
//! `\n`, `\t` and `\\` stand for the end of a line, a tab and a backslash.
//!   stdin  <- `SIZE <width> <height> <zoom>`, before the first `LOAD`
//!             `MOVE <x> <y> <held>` | `OUT`: the pointer
//!             `PRESS <button> <x> <y> <held>` | `RELEASE ...`
//!             `WHEEL <x> <y> <right> <down> <held>`: in notches
//!             `KEY <0|1> <keyval> <held>` | `TEXT <typed>`
//!             `PREEDIT <cursor> <text>` | `COMMIT <text>`: from an input method
//!             `FOCUS <0|1>` | `COPY` | `CUT` | `PASTE <text>`
//!             `GO <-1|1> <url>`: to that page of the history, or to a new one
//!             `RELOAD`
//!             `FIND <text>`, without one it is over | `SEEK <-1|1>`: the next find
//!             `PICK <entry>`: of `LIST`, -1 for none
//!             `ANSWER <0|1> <text>`: to `ASK`
//!             `TAKEN` | `SHOW <0|1>`: whether the app shows the page. After ten
//!             minutes without it the page is left, or when memory gets short
//!             `LEAVE`: windows that the page has opened stay
//!   stdout -> `FRAME <width> <height> <x> <y> <width> <height>`: the page, and
//!             the part of it that is in the file
//!             `AT <loading> <back> <forward> <secure> <url>`
//!             `STEP <url>`, a tab and the address of the page that came after it
//!             `LED <url>`, a tab and the address that the server leads to instead
//!             `TITLE <text>` | `CURSOR <name in CSS>` | `HINT <text>`
//!             `CARET <x> <y> <width> <height> <1: password>` | `CARET`: outside
//!             a field
//!             `LIST <x> <y> <width> <height>`, then for each entry a tab, its
//!             kind and its text. The kind adds 1 for the chosen one, 2 for one
//!             that can be chosen, 4 for one of a group and 8 for a group.
//!             `LIST`: the page has closed it
//!             `MENU <x> <y> <1: selection, 2: field>`, a tab and the link
//!             `ASK <0: tell, 1: yes or no, 2: text, 3: leave>`, a tab, the
//!             question, a tab and the text that is there already
//!             `COPIED <text>` | `FULL <0|1>` | `FOUND <how many>`
//!             `TAB <url>`: opened with the middle button or with Ctrl
//!             `LOST <url>`: no server answers there
//!             `KEPT <host> <name> <value>`: a cookie for the next helper, see [`KEPT`]
//!             `UNSEEN <why>` | `AGAIN`: another helper has to show the page
//!             `GONE`: the page is closed

use super::emit;
use super::linux::{open_webkit, sym, uri_to_string};
use super::pages::{self, Later, Page, Ptr, Rgba, Str, api, connect, library};
use std::cell::{Cell, OnceCell, RefCell};
use std::ffi::{CStr, CString, c_char, c_int, c_uint, c_void};
use std::fs::File;
use std::os::unix::fs::FileExt;

library! { Extra:
    g_type_query(usize, *mut TypeQuery);
    g_type_register_static_simple(usize, Str, c_uint, *const c_void, c_uint, *const c_void, c_uint) -> usize;
    g_signal_override_class_handler(Str, usize, *const c_void);
    g_object_ref(Ptr) -> Ptr;
    g_object_unref(Ptr);
    g_strdup(Str) -> *mut c_char;
    g_free(Ptr);
    g_list_append(Ptr, Ptr) -> Ptr;
    g_list_nth_data(Ptr, c_uint) -> Ptr;
    g_list_free(Ptr);
    g_source_remove(c_uint) -> c_int;
    soup_cookie_get_name(Ptr) -> Str;
    soup_cookie_get_value(Ptr) -> Str;
    g_get_monotonic_time() -> i64;

    gtk_offscreen_window_new() -> Ptr;
    gtk_offscreen_window_get_surface(Ptr) -> Ptr;
    gtk_container_remove(Ptr, Ptr);
    gtk_window_resize(Ptr, c_int, c_int);
    gtk_widget_get_parent(Ptr) -> Ptr;
    gtk_widget_get_window(Ptr) -> Ptr;
    gtk_widget_get_has_tooltip(Ptr) -> c_int;
    gtk_widget_realize(Ptr);
    gtk_widget_event(Ptr, Ptr) -> c_int;
    gtk_widget_hide(Ptr);
    gtk_widget_show(Ptr);
    gdk_window_freeze_updates(Ptr);
    gdk_window_thaw_updates(Ptr);
    gtk_clipboard_request_text(Ptr, unsafe extern "C" fn(Ptr, Str, Ptr), Ptr);
    gtk_clipboard_clear(Ptr);
    gdk_atom_intern(Str, c_int) -> Ptr;
    gdk_selection_owner_get(Ptr) -> Ptr;
    gdk_display_sync(Ptr);
    gdk_error_trap_push();
    gdk_error_trap_pop_ignored();
    gdk_display_get_default_seat(Ptr) -> Ptr;
    gdk_seat_get_pointer(Ptr) -> Ptr;
    gdk_seat_get_keyboard(Ptr) -> Ptr;
    gdk_event_new(c_int) -> Ptr;
    gdk_event_free(Ptr);
    gdk_event_set_device(Ptr, Ptr);
    gdk_window_get_cursor(Ptr) -> Ptr;
    gdk_cursor_new_from_name(Ptr, Str) -> Ptr;
    gdk_unicode_to_keyval(u32) -> c_uint;
    gdk_keymap_get_for_display(Ptr) -> Ptr;
    gdk_keymap_get_entries_for_keyval(Ptr, c_uint, *mut *mut [c_uint; 3], *mut c_int) -> c_int;

    cairo_surface_map_to_image(Ptr, *const Area) -> Ptr;
    cairo_surface_unmap_image(Ptr, Ptr);
    cairo_image_surface_get_data(Ptr) -> *const u8;
    cairo_image_surface_get_stride(Ptr) -> c_int;

    jsc_value_to_string(Ptr) -> *mut c_char;
    webkit_web_view_get_find_controller(Ptr) -> Ptr;
    webkit_find_controller_search(Ptr, Str, u32, c_uint);
    webkit_find_controller_search_next(Ptr);
    webkit_find_controller_search_previous(Ptr);
    webkit_find_controller_search_finish(Ptr);
    webkit_web_context_get_type() -> usize;
    webkit_website_data_manager_new_ephemeral() -> Ptr;
    webkit_memory_pressure_settings_new() -> Ptr;
    webkit_memory_pressure_settings_set_memory_limit(Ptr, c_uint);
    webkit_memory_pressure_settings_free(Ptr);
    webkit_cookie_manager_get_cookies(Ptr, Str, Ptr, unsafe extern "C" fn(Ptr, Ptr, Ptr), Ptr);
    webkit_cookie_manager_get_cookies_finish(Ptr, Ptr, *mut Ptr) -> Ptr;
    webkit_back_forward_list_get_nth_item(Ptr, c_int) -> Ptr;
    webkit_web_view_go_to_back_forward_list_item(Ptr, Ptr);
    webkit_web_view_get_type() -> usize;
    webkit_web_view_set_background_color(Ptr, *const Rgba);
    webkit_web_view_evaluate_javascript(Ptr, Str, isize, Str, Str, Ptr, unsafe extern "C" fn(Ptr, Ptr, Ptr), Ptr);
    webkit_web_view_evaluate_javascript_finish(Ptr, Ptr, *mut Ptr) -> Ptr;
    webkit_web_view_execute_editing_command(Ptr, Str);
    webkit_web_view_execute_editing_command_with_argument(Ptr, Str, Str);
    webkit_web_view_set_zoom_level(Ptr, f64);
    webkit_web_view_set_input_method_context(Ptr, Ptr);
    webkit_input_method_context_get_type() -> usize;
    webkit_input_method_context_get_input_purpose(Ptr) -> c_int;
    webkit_input_method_underline_new(c_uint, c_uint) -> Ptr;
    webkit_option_menu_get_n_items(Ptr) -> c_uint;
    webkit_option_menu_get_item(Ptr, c_uint) -> Ptr;
    webkit_option_menu_activate_item(Ptr, c_uint);
    webkit_option_menu_close(Ptr);
    webkit_option_menu_item_get_label(Ptr) -> Str;
    webkit_option_menu_item_is_group_label(Ptr) -> c_int;
    webkit_option_menu_item_is_group_child(Ptr) -> c_int;
    webkit_option_menu_item_is_enabled(Ptr) -> c_int;
    webkit_option_menu_item_is_selected(Ptr) -> c_int;
    webkit_hit_test_result_context_is_selection(Ptr) -> c_int;
    webkit_hit_test_result_context_is_editable(Ptr) -> c_int;
    webkit_hit_test_result_get_link_uri(Ptr) -> Str;
    webkit_script_dialog_ref(Ptr) -> Ptr;
    webkit_script_dialog_unref(Ptr);
    webkit_script_dialog_get_dialog_type(Ptr) -> c_int;
    webkit_script_dialog_get_message(Ptr) -> Str;
    webkit_script_dialog_confirm_set_confirmed(Ptr, c_int);
    webkit_script_dialog_prompt_get_default_text(Ptr) -> Str;
    webkit_script_dialog_prompt_set_text(Ptr, Str);
    webkit_script_dialog_close(Ptr);
}

/// The functions of GObject that take any number of arguments.
struct Varied {
    g_object_new: unsafe extern "C" fn(usize, Str, ...) -> Ptr,
    g_signal_emit_by_name: unsafe extern "C" fn(Ptr, Str, ...),
    g_signal_chain_from_overridden_handler: unsafe extern "C" fn(Ptr, ...),
}

#[repr(C)]
pub(super) struct TypeQuery {
    kind: usize,
    name: Str,
    class_size: c_uint,
    instance_size: c_uint,
}

/// A `GdkRectangle`.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Area {
    x: c_int,
    y: c_int,
    width: c_int,
    height: c_int,
}

impl Area {
    fn and(self, other: Self) -> Self {
        let (x, y) = (self.x.min(other.x), self.y.min(other.y));
        let (right, bottom) = ((self.x + self.width).max(other.x + other.width), (self.y + self.height).max(other.y + other.height));
        Self { x, y, width: right - x, height: bottom - y }
    }

    /// The part of it on a page of this size.
    fn on(self, (width, height): (c_int, c_int)) -> Option<Self> {
        let (x, y) = (self.x.max(0), self.y.max(0));
        let (right, bottom) = ((self.x + self.width).min(width), (self.y + self.height).min(height));
        (right > x && bottom > y).then_some(Self { x, y, width: right - x, height: bottom - y })
    }
}

/// The events of GDK that are sent to the page, with the fields up to the last
/// one that is set here. `gdk_event_new` makes room for the whole event.
#[repr(C)]
struct PointerEvent {
    kind: c_int,
    window: Ptr,
    send_event: i8,
    time: u32,
    x: f64,
    y: f64,
    axes: Ptr,
    held: c_uint,
    button: c_uint,
}

#[repr(C)]
struct WheelEvent {
    kind: c_int,
    window: Ptr,
    send_event: i8,
    time: u32,
    x: f64,
    y: f64,
    held: c_uint,
    direction: c_int,
    device: Ptr,
    x_root: f64,
    y_root: f64,
    right: f64,
    down: f64,
}

#[repr(C)]
struct KeyEvent {
    kind: c_int,
    window: Ptr,
    send_event: i8,
    time: u32,
    held: c_uint,
    keyval: c_uint,
    length: c_int,
    string: Ptr,
    keycode: u16,
}

#[repr(C)]
struct CrossingEvent {
    kind: c_int,
    window: Ptr,
    send_event: i8,
    subwindow: Ptr,
    time: u32,
    x: f64,
    y: f64,
}

#[repr(C)]
struct FocusEvent {
    kind: c_int,
    window: Ptr,
    send_event: i8,
    on: i16,
}

/// Where the overridden functions stand in the class of `WebKitInputMethodContext`:
/// after that of `GObject`, with 17 pointers, and five signals.
#[repr(C)]
struct InputClass {
    before: [Ptr; 22],
    set_enable_preedit: Ptr,
    get_preedit: unsafe extern "C" fn(Ptr, *mut *mut c_char, *mut Ptr, *mut c_uint),
    filter_key_event: Ptr,
    notify_focus_in: Ptr,
    notify_focus_out: unsafe extern "C" fn(Ptr),
    notify_cursor_area: unsafe extern "C" fn(Ptr, c_int, c_int, c_int, c_int),
}

/// The biggest page that is drawn, in each direction.
const MOST: c_int = 8192;

#[derive(Debug, PartialEq)]
pub(super) enum Line {
    Size(c_int, c_int, f64),
    Move(f64, f64, c_uint),
    Out,
    Button { down: bool, button: c_uint, x: f64, y: f64, held: c_uint },
    Wheel { x: f64, y: f64, right: f64, down: f64, held: c_uint },
    Key { down: bool, keyval: c_uint, held: c_uint },
    Text(String),
    Preedit(c_uint, CString),
    Commit(CString),
    Focus(bool),
    Copy,
    Cut,
    Paste(String),
    Go(c_int, CString),
    Reload,
    Find(CString),
    Seek(i32),
    Pick(c_int),
    Answer(bool, CString),
    Taken,
    Show(bool),
    Leave,
}

pub(super) fn parse(line: &str) -> Option<Line> {
    fn next<'a, T: std::str::FromStr>(words: &mut impl Iterator<Item = &'a str>) -> Option<T> {
        words.next()?.parse().ok()
    }
    let (verb, rest) = line.split_once(' ').unwrap_or((line, ""));
    let (first, more) = rest.split_once(' ').unwrap_or((rest, ""));
    let words = &mut rest.split(' ');
    Some(match verb {
        "SIZE" => {
            let side = |n: c_int| (1..=MOST).contains(&n).then_some(n);
            Line::Size(side(next(words)?)?, side(next(words)?)?, next(words).filter(|zoom| (0.25..=5.0).contains(zoom))?)
        }
        "MOVE" => Line::Move(next(words)?, next(words)?, next(words)?),
        "OUT" => Line::Out,
        "PRESS" | "RELEASE" => Line::Button { down: verb == "PRESS", button: next(words)?, x: next(words)?, y: next(words)?, held: next(words)? },
        "WHEEL" => Line::Wheel { x: next(words)?, y: next(words)?, right: next(words)?, down: next(words)?, held: next(words)? },
        "KEY" => Line::Key { down: next::<u8>(words)? == 1, keyval: next(words)?, held: next(words)? },
        "TEXT" => Line::Text(plain(rest)),
        "PREEDIT" => Line::Preedit(first.parse().ok()?, CString::new(plain(more)).ok()?),
        "COMMIT" => Line::Commit(CString::new(plain(rest)).ok()?),
        "FOCUS" => Line::Focus(rest == "1"),
        "COPY" => Line::Copy,
        "CUT" => Line::Cut,
        "PASTE" => Line::Paste(plain(rest)),
        "GO" if !more.is_empty() => Line::Go(first.parse().ok().filter(|way| [-1, 1].contains(way))?, CString::new(more).ok()?),
        "RELOAD" => Line::Reload,
        "FIND" => Line::Find(CString::new(plain(rest)).ok()?),
        "SEEK" => Line::Seek(next(words)?),
        "PICK" => Line::Pick(next(words)?),
        "ANSWER" => Line::Answer(first == "1", CString::new(plain(more)).ok()?),
        "TAKEN" => Line::Taken,
        "SHOW" => Line::Show(rest == "1"),
        "LEAVE" => Line::Leave,
        _ => return None,
    })
}

/// A text on one line. [`plain`] turns it back.
fn escaped(text: &str) -> String {
    text.replace('\\', "\\\\").replace('\n', "\\n").replace('\t', "\\t").replace('\r', "")
}

fn plain(text: &str) -> String {
    let mut chars = text.chars();
    let mut out = String::with_capacity(text.len());
    while let Some(c) = chars.next() {
        out.push(match c {
            '\\' => match chars.next() {
                Some('n') => '\n',
                Some('t') => '\t',
                Some(other) => other,
                None => break,
            },
            c => c,
        });
    }
    out
}

/// The pixels of Cairo, whole numbers of 32 bits with alpha first, as RGBA. A page lets nothing through.
fn rgba(pixels: &[u8], out: &mut Vec<u8>) {
    out.extend(pixels.as_chunks::<4>().0.iter().flat_map(|p| {
        let p = u32::from_ne_bytes(*p);
        [(p >> 16) as u8, (p >> 8) as u8, p as u8, 0xff]
    }));
}

/// Put `area` of a page into `page`, all its pixels in lines of `width`, and
/// tell which part of it is new. `row` gives the lines of the area.
///
/// WebKit draws a page with anything that moves again and again as a whole.
fn news<'a>(page: &mut [u8], width: usize, area: Area, row: impl Fn(usize) -> &'a [u8]) -> Option<Area> {
    let (mut top, mut bottom, mut left, mut right) = (usize::MAX, 0, usize::MAX, 0);
    for y in 0..area.height as usize {
        let new = row(y);
        let from = ((area.y as usize + y) * width + area.x as usize) * 4;
        let old = &mut page[from..from + new.len()];
        if new != old {
            let differs = |(old, new): (&[u8], &[u8])| old != new;
            let (old_pixels, new_pixels) = (old.chunks_exact(4), new.chunks_exact(4));
            left = left.min(old_pixels.clone().zip(new_pixels.clone()).position(differs).unwrap_or(0));
            right = right.max(area.width as usize - old_pixels.rev().zip(new_pixels.rev()).position(differs).unwrap_or(0));
            (top, bottom) = (top.min(y), y + 1);
            old.copy_from_slice(new);
        }
    }
    (bottom > 0).then(|| Area { x: area.x + left as c_int, y: area.y + top as c_int, width: (right - left) as c_int, height: (bottom - top) as c_int })
}

/// The cursors that a page can ask for.
const CURSORS: [&CStr; 26] = [
    c"default", c"pointer", c"text", c"wait", c"progress", c"help", c"crosshair", c"move", c"not-allowed", c"no-drop", c"grab", c"grabbing", c"all-scroll",
    c"col-resize", c"row-resize", c"ew-resize", c"ns-resize", c"nesw-resize", c"nwse-resize", c"zoom-in", c"zoom-out", c"none", c"cell", c"copy", c"alias", c"vertical-text",
];

struct Hidden {
    gtk: Extra,
    varied: Varied,
    /// The page's place in memory, see the head of this file.
    pixels: File,
    /// The types of the view and of what stands for an input method.
    view: usize,
    input: usize,
    /// WebKit does not hear about any further window of the view.
    held: Cell<bool>,
    shown: OnceCell<Shown>,
}

/// The page while there is one.
struct Shown {
    page: &'static Page,
    /// The offscreen window.
    window: Ptr,
    input: Ptr,
    cursors: Vec<Ptr>,
    size: Cell<(c_int, c_int)>,
    zoom: Cell<f64>,
    /// Pictures in a row that were nothing new for the app, and whether WebKit waits.
    still: Cell<u32>,
    frozen: Cell<bool>,
    /// What has changed since the last `FRAME`.
    dirty: Cell<Option<Area>>,
    /// The pixels as Cairo has them, of the page that the app knows.
    known: RefCell<Vec<u8>>,
    /// The app has not taken the last `FRAME` yet.
    waits: Cell<bool>,
    /// Pictures since the first page arrived, and the seconds since then.
    /// Before that there is only white.
    frames: Cell<Option<u32>>,
    seconds: Cell<u32>,
    at: Cell<(f64, f64)>,
    list: Cell<Ptr>,
    question: Cell<Ptr>,
    preedit: RefCell<(CString, c_uint)>,
    /// How many times more to look for something that the page has copied.
    looks: Cell<u32>,
    /// The selected text, in case nothing comes through the clipboard.
    selected: RefCell<String>,
    /// What is pasted right now, see [`paste`].
    pasted: RefCell<CString>,
    /// The page is being asked for the hint under the pointer.
    asks_hint: Cell<bool>,
    /// Something fills the page, for the whole screen.
    full: Cell<bool>,
    /// The address of the page after which another one was put into the history,
    /// until that one shows.
    step: RefCell<Option<String>>,
    /// The timer that runs while the app does not show the page, and its turns.
    away: Cell<c_uint>,
    turns: Cell<u32>,
    /// The page is left once this many hosts have told their cookies.
    leaves: Cell<usize>,
    said: RefCell<[String; 3]>,
}

thread_local! {
    static HIDDEN: OnceCell<&'static Hidden> = const { OnceCell::new() };
}

fn hidden() -> Option<&'static Hidden> {
    HIDDEN.with(|hidden| hidden.get().copied())
}

/// The functions and what is drawn, once there is something.
fn both() -> Option<(&'static Extra, &'static Shown)> {
    let hidden = hidden()?;
    Some((&hidden.gtk, hidden.shown.get()?))
}

/// The first page has no window from now on. Its pixels go to `pixels`.
/// Before the first window, after `gtk_init_check`.
pub(super) fn begin(pixels: File) -> bool {
    let start = || unsafe {
        let gtk = Extra::load()?;
        let webkit = open_webkit();
        let varied = Varied {
            g_object_new: sym(webkit, c"g_object_new")?,
            g_signal_emit_by_name: sym(webkit, c"g_signal_emit_by_name")?,
            g_signal_chain_from_overridden_handler: sym(webkit, c"g_signal_chain_from_overridden_handler")?,
        };
        let inherit = |from: usize, name: &CStr, class: *const c_void| {
            let mut size = TypeQuery { kind: 0, name: std::ptr::null(), class_size: 0, instance_size: 0 };
            (gtk.g_type_query)(from, &mut size);
            (gtk.g_type_register_static_simple)(from, name.as_ptr(), size.class_size, class, size.instance_size, std::ptr::null(), 0)
        };
        let view = inherit((gtk.webkit_web_view_get_type)(), c"AuroraView", std::ptr::null());
        (gtk.g_signal_override_class_handler)(c"hierarchy-changed".as_ptr(), view, on_hierarchy as *const c_void);
        let input = inherit((gtk.webkit_input_method_context_get_type)(), c"AuroraInput", input_class as *const c_void);
        Some(Hidden { gtk, varied, pixels, view, input, held: Cell::new(false), shown: OnceCell::new() })
    };
    start().is_some_and(|started| HIDDEN.with(|hidden| hidden.set(Box::leak(Box::new(started))).is_ok()))
}

/// The most memory for the process that draws the page, in megabytes. From a third
/// of it on WebKit throws away what it does not need. By itself it takes 3 GB.
const MEMORY: c_uint = 1800;

/// A private session, like the one of the windows, but with a limit for its
/// memory. `None` when the first page gets a window.
pub(super) fn new_context() -> Option<Ptr> {
    let Hidden { gtk, varied, .. } = hidden()?;
    let no_more: Ptr = std::ptr::null_mut();
    unsafe {
        let memory = (gtk.webkit_memory_pressure_settings_new)();
        (gtk.webkit_memory_pressure_settings_set_memory_limit)(memory, MEMORY);
        let data = (gtk.webkit_website_data_manager_new_ephemeral)();
        let context = (varied.g_object_new)((gtk.webkit_web_context_get_type)(), c"website-data-manager".as_ptr(), data, c"memory-pressure-settings".as_ptr(), memory, no_more);
        (gtk.g_object_unref)(data);
        (gtk.webkit_memory_pressure_settings_free)(memory);
        Some(context)
    }
}

/// The web view of the first page. `None` when it gets a window.
pub(super) fn new_view(context: Ptr) -> Option<Ptr> {
    let hidden = hidden()?;
    let no_more: Ptr = std::ptr::null_mut();
    let view = unsafe { (hidden.varied.g_object_new)(hidden.view, c"web-context".as_ptr(), context, c"is-ephemeral".as_ptr(), 1 as c_int, no_more) };
    // #1f2a35, the ground of Steam's store beside the bar for scrolling. Without it the sales
    // have a white strip there. Payment pages, which may count on white, never come here.
    let ground = Rgba { red: 31.0 / 255.0, green: 42.0 / 255.0, blue: 53.0 / 255.0, alpha: 1.0 };
    unsafe { (hidden.gtk.webkit_web_view_set_background_color)(view, &ground) };
    Some(view)
}

pub(super) fn is(page: &Page) -> bool {
    both().is_some_and(|(_, shown)| std::ptr::eq(shown.page, page))
}

/// WebKit learns from this in which window the view is.
unsafe extern "C" fn on_hierarchy(view: Ptr, before: Ptr) {
    if let Some(hidden) = hidden().filter(|hidden| !hidden.held.get()) {
        unsafe { (hidden.varied.g_signal_chain_from_overridden_handler)(view, before) };
    }
}

/// Move the view of `page` out of its window. The order matters: when that
/// window is realized after the other one shows, the page counts as hidden.
pub(super) fn take(page: &'static Page) {
    let Some(hidden) = hidden() else { return };
    let (api, gtk, view) = (api(), &hidden.gtk, page.view);
    unsafe {
        let window = (gtk.gtk_offscreen_window_new)();
        hidden.held.set(true);
        (gtk.g_object_ref)(view);
        (gtk.gtk_container_remove)((gtk.gtk_widget_get_parent)(view), view);
        (api.gtk_container_add)(window, view);
        (gtk.g_object_unref)(view);

        let no_more: Ptr = std::ptr::null_mut();
        let input = (hidden.varied.g_object_new)(hidden.input, std::ptr::null(), no_more);
        (gtk.webkit_web_view_set_input_method_context)(view, input);
        let display = (api.gdk_display_get_default)();
        let shown = Shown {
            page,
            window,
            input,
            cursors: CURSORS.map(|name| (gtk.gdk_cursor_new_from_name)(display, name.as_ptr())).into(),
            size: Cell::new((1, 1)),
            zoom: Cell::new(1.0),
            still: Cell::new(0),
            frozen: Cell::new(false),
            dirty: Cell::new(None),
            known: RefCell::default(),
            waits: Cell::new(false),
            frames: Cell::new(None),
            seconds: Cell::new(0),
            at: Cell::new((0.0, 0.0)),
            list: Cell::new(std::ptr::null_mut()),
            question: Cell::new(std::ptr::null_mut()),
            preedit: RefCell::default(),
            looks: Cell::new(0),
            selected: RefCell::default(),
            pasted: RefCell::default(),
            asks_hint: Cell::new(false),
            full: Cell::new(false),
            step: RefCell::default(),
            away: Cell::new(0),
            turns: Cell::new(0),
            leaves: Cell::new(0),
            said: RefCell::default(),
        };
        if hidden.shown.set(shown).is_err() {
            return;
        }
        let content = (api.webkit_web_view_get_user_content_manager)(view);
        let (all_frames, before_the_page) = (0, 0);
        for script in [NO_DRAG, PLAY_ON] {
            let script = (api.webkit_user_script_new)(script.as_ptr(), all_frames, before_the_page, std::ptr::null(), std::ptr::null());
            (api.webkit_user_content_manager_add_script)(content, script);
        }
        let (sizes, early): (Vec<_>, Vec<_>) = EARLY.take().into_iter().partition(|line| matches!(line, Line::Size(..)));
        sizes.into_iter().for_each(on_line);
        let data = std::ptr::from_ref(page) as Ptr;
        for (object, signal, handler) in [
            (window, c"damage-event", on_damage as *const c_void),
            (window, c"key-press-event", pages::on_key as *const c_void),
            (page.window, c"destroy", on_gone as *const c_void),
            (view, c"notify::has-tooltip", on_hint as *const c_void),
            (view, c"show-option-menu", on_list as *const c_void),
            (view, c"context-menu", on_menu as *const c_void),
            (view, c"script-dialog", on_question as *const c_void),
            (view, c"load-failed", on_lost as *const c_void),
            ((gtk.webkit_web_view_get_find_controller)(view), c"found-text", on_found as *const c_void),
            ((gtk.webkit_web_view_get_find_controller)(view), c"failed-to-find-text", on_not_found as *const c_void),
            ((api.webkit_web_view_get_back_forward_list)(view), c"changed", on_history as *const c_void),
            (view, c"enter-fullscreen", on_full as *const c_void),
            (view, c"leave-fullscreen", on_not_full as *const c_void),
        ] {
            connect(object, signal, handler, data);
        }
        (gtk.gtk_widget_realize)(window);
        (gtk.gtk_widget_realize)(page.window);
        (api.gtk_widget_show_all)(window);
        (api.gtk_widget_grab_focus)(view);
        connect((gtk.gtk_widget_get_window)(view), c"notify::cursor", on_cursor as *const c_void, std::ptr::null_mut());
        early.into_iter().for_each(on_line);
    }
}

/// A drag of the browser would need the desktop to take part in it. Here it
/// would begin, leave its picture on the desktop and never arrive anywhere.
/// Pages that move things with the events of the mouse are not affected.
/// shortcut: windows that the page opens share the script, so nothing is dragged
/// there either. They need a content manager of their own to have it back.
const NO_DRAG: &CStr = c"addEventListener('dragstart', event => { event.preventDefault(); event.stopImmediatePropagation(); }, true)";

/// WebKit stops the videos of a page that is not shown. Steam's player takes that
/// for a click of the player on pause, and would not go on with a trailer later.
const PLAY_ON: &CStr = c"(() => {
    let playing = [];
    addEventListener('visibilitychange', () => {
        if (document.hidden) playing = [...document.querySelectorAll('video')].filter(video => !video.paused);
        else setTimeout(() => playing.forEach(video => video.paused && video.play()), 100);
    }, true);
})()";

thread_local! {
    /// What was said before there was a page: its size, and who has the keyboard.
    static EARLY: RefCell<Vec<Line>> = const { RefCell::new(Vec::new()) };
}

fn resize(gtk: &Extra, shown: &Shown, (width, height, zoom): (c_int, c_int, f64)) {
    shown.size.set((width, height));
    shown.zoom.set(zoom);
    unsafe {
        (api().gtk_widget_set_size_request)(shown.page.view, width, height);
        (gtk.gtk_window_resize)(shown.window, width, height);
        (gtk.webkit_web_view_set_zoom_level)(shown.page.view, zoom);
    }
}

// ---------- what the app hears ----------

/// WebKit has drawn something, and draws the next picture when this one is done.
/// After half a second in which nothing came of it for the app, that is held up
/// for a quarter of a second each time: on the front of the store it takes a
/// whole processor core otherwise, without a pixel that changes. The app may not
/// draw either, on another workspace. Whatever it says ends that at once.
unsafe extern "C" fn on_damage(_: Ptr, event: Ptr, _: Ptr) -> c_int {
    #[repr(C)]
    struct Damage {
        kind: c_int,
        window: Ptr,
        send_event: i8,
        area: Area,
    }
    if let Some((gtk, shown)) = both() {
        let area = unsafe { (*event.cast::<Damage>()).area };
        shown.dirty.set(Some(shown.dirty.get().map_or(area, |before| before.and(area))));
        shown.frames.set(shown.frames.get().map(|n| n.saturating_add(1)));
        shown.still.set(shown.still.get() + 1);
        send_pixels();
        if shown.still.get() > HALF_A_SECOND && !shown.frozen.replace(true) {
            unsafe {
                (gtk.gdk_window_freeze_updates)((gtk.gtk_widget_get_window)(shown.window));
                (api().g_timeout_add)(250, on_quarter, std::ptr::null_mut());
            }
        }
    }
    0
}

/// With 60 pictures a second.
const HALF_A_SECOND: u32 = 30;

unsafe extern "C" fn on_quarter(_: Ptr) -> c_int {
    if let Some((gtk, shown)) = both().filter(|(_, shown)| !shown.page.closed.get()) {
        thaw(gtk, shown);
    }
    0
}

fn thaw(gtk: &Extra, shown: &Shown) {
    if shown.frozen.replace(false) {
        unsafe { (gtk.gdk_window_thaw_updates)((gtk.gtk_widget_get_window)(shown.window)) };
    }
}

/// Hand over what has changed, when there is something and the app can take it.
fn send_pixels() {
    let Some((hidden, shown)) = hidden().and_then(|hidden| Some((hidden, hidden.shown.get()?))) else { return };
    if shown.waits.get() || shown.frames.get().is_none() {
        return;
    }
    let (size, gtk) = (shown.size.get(), &hidden.gtk);
    let (width, whole) = (size.0 as usize, size.0 as usize * size.1 as usize * 4);
    let mut known = shown.known.borrow_mut();
    let resized = known.len() != whole;
    let everything = Area { x: 0, y: 0, width: size.0, height: size.1 };
    let Some(area) = shown.dirty.take().and_then(|area| if resized { Some(everything) } else { area.on(size) }) else { return };
    let changed = unsafe {
        let surface = (gtk.gtk_offscreen_window_get_surface)(shown.window);
        if surface.is_null() {
            return;
        }
        let image = (gtk.cairo_surface_map_to_image)(surface, &area);
        let (data, stride) = ((gtk.cairo_image_surface_get_data)(image), (gtk.cairo_image_surface_get_stride)(image) as usize);
        // None while the window has not followed a new size.
        let changed = (!data.is_null()).then(|| {
            known.resize(whole, 0);
            news(&mut known, width, area, |y| std::slice::from_raw_parts(data.add(y * stride), area.width as usize * 4))
        });
        (gtk.cairo_surface_unmap_image)(surface, image);
        changed.flatten()
    };
    let Some(area) = changed.map(|part| if resized { everything } else { part }) else { return };
    let row = area.width as usize * 4;
    let mut pixels = Vec::with_capacity(row * area.height as usize);
    for y in area.y as usize..(area.y + area.height) as usize {
        let from = (y * width + area.x as usize) * 4;
        rgba(&known[from..from + row], &mut pixels);
    }
    if hidden.pixels.write_all_at(&pixels, 0).is_ok() {
        shown.waits.set(true);
        shown.still.set(0);
        emit(&format!("FRAME {} {} {} {} {} {}", size.0, size.1, area.x, area.y, area.width, area.height));
    }
}

/// Say what is new about the page: its address, what the arrows can do, its title.
pub(super) fn tell(page: &Page, loading: bool, forward: bool, secure: bool) {
    let Some((_, shown)) = both().filter(|(_, shown)| std::ptr::eq(shown.page, page)) else { return };
    let title = uri_to_string(unsafe { (api().webkit_web_view_get_title)(page.view) }).unwrap_or_default();
    let flags = [loading, pages::can_go_back(page), forward, secure].map(|on| if on { "1" } else { "0" }).join(" ");
    say(shown, 0, format!("AT {flags} {}", page.at.borrow()));
    // A script has changed the address. Any other page comes to `arrived`.
    if shown.step.borrow().as_ref().is_some_and(|from| *from != *page.at.borrow()) {
        tell_step(shown);
    }
    say(shown, 1, format!("TITLE {}", escaped(&title)));
}

/// Say it when it differs from the last line in this `place`.
fn say(shown: &Shown, place: usize, line: String) {
    let said = &mut shown.said.borrow_mut()[place];
    if *said != line {
        emit(&line);
        *said = line;
    }
}

/// After `AT`, or the app could take the new address for one without a step.
fn tell_step(shown: &Shown) {
    if let Some(from) = shown.step.take() {
        emit(&format!("STEP {from}\t{}", shown.page.at.borrow()));
    }
}

/// The server has led the load from the address `from` to another one.
pub(super) fn led(page: &Page, from: &str) {
    if is(page) {
        emit(&format!("LED {from}\t{}", page.began.borrow()));
    }
}

/// A page has arrived. After the first one, look whether it can be seen.
pub(super) fn arrived(page: &Page) {
    let Some((_, shown)) = both().filter(|(_, shown)| std::ptr::eq(shown.page, page)) else { return };
    tell_step(shown);
    if shown.frames.get().is_none() {
        shown.frames.set(Some(0));
        unsafe { (api().g_timeout_add)(1000, on_second, std::ptr::null_mut()) };
    }
}

/// The page tells by itself that it is hidden. A page that waits for its styles
/// is not drawn either, however long that takes, so the seconds count from the
/// end of the load. Not while the app does not show the page.
unsafe extern "C" fn on_second(_: Ptr) -> c_int {
    unsafe extern "C" fn seen(view: Ptr, answer: Ptr, _: Ptr) {
        let on_show = both().is_some_and(|(_, shown)| shown.away.get() == 0);
        if unsafe { answer_of(view, answer) }.is_some_and(|state| state != "visible" && on_show) {
            emit("UNSEEN WebKit counts the page as hidden");
        }
    }
    let Some((_, shown)) = both().filter(|(_, shown)| !shown.page.closed.get()) else { return 0 };
    if unsafe { (api().webkit_web_view_is_loading)(shown.page.view) } != 0 || shown.away.get() != 0 {
        return 1;
    }
    let second = shown.seconds.get() + 1;
    shown.seconds.set(second);
    if second == 3 {
        ask(shown, "document.visibilityState", seen);
    }
    if second < 10 {
        return 1;
    }
    if shown.frames.get() == Some(0) {
        emit("UNSEEN no picture came in 10 seconds");
    }
    0
}

/// Run a script in the page. Its answer comes as a text, see [`answer_of`].
fn ask(shown: &Shown, script: &str, done: unsafe extern "C" fn(Ptr, Ptr, Ptr)) {
    let (Some((gtk, _)), Ok(script)) = (both(), CString::new(script)) else { return };
    let none = std::ptr::null;
    unsafe { (gtk.webkit_web_view_evaluate_javascript)(shown.page.view, script.as_ptr(), -1, none(), none(), std::ptr::null_mut(), done, std::ptr::null_mut()) };
}

unsafe fn answer_of(view: Ptr, answer: Ptr) -> Option<String> {
    let (gtk, _) = both()?;
    unsafe {
        let value = (gtk.webkit_web_view_evaluate_javascript_finish)(view, answer, std::ptr::null_mut());
        if value.is_null() {
            return None;
        }
        let text = (gtk.jsc_value_to_string)(value);
        let read = CStr::from_ptr(text).to_string_lossy().into_owned();
        (gtk.g_free)(text.cast());
        (gtk.g_object_unref)(value);
        Some(read)
    }
}

unsafe extern "C" fn on_gone(_: Ptr, _: Ptr) {
    emit("GONE");
    if let Some((_, shown)) = both() {
        unsafe { (api().gtk_widget_destroy)(shown.window) };
    }
}

/// GDK hands out the same cursor for the same name each time.
unsafe extern "C" fn on_cursor(window: Ptr, _: Ptr, _: Ptr) {
    let Some((gtk, shown)) = both() else { return };
    let cursor = unsafe { (gtk.gdk_window_get_cursor)(window) };
    let name = CURSORS[shown.cursors.iter().position(|c| !cursor.is_null() && *c == cursor).unwrap_or(0)];
    say(shown, 2, format!("CURSOR {}", name.to_string_lossy()));
}

/// WebKit keeps the text of a hint for GTK, which would show it on the desktop.
/// shortcut: a hint inside a frame of another site does not show, until WebKit tells it.
unsafe extern "C" fn on_hint(_: Ptr, _: Ptr, _: Ptr) {
    unsafe extern "C" fn found(view: Ptr, answer: Ptr, _: Ptr) {
        let text = unsafe { answer_of(view, answer) }.unwrap_or_default();
        if let Some((_, shown)) = both() {
            shown.asks_hint.set(false);
        }
        emit(&format!("HINT {}", escaped(&text)));
    }
    let Some((gtk, shown)) = both() else { return };
    if unsafe { (gtk.gtk_widget_get_has_tooltip)(shown.page.view) } == 0 {
        emit("HINT ");
    } else if !shown.asks_hint.replace(true) {
        let ((x, y), zoom) = (shown.at.get(), shown.zoom.get());
        ask(shown, &format!("(() => {{ for (let e = document.elementFromPoint({}, {}); e; e = e.parentElement) if (e.title) return e.title; return ''; }})()", x / zoom, y / zoom), found);
    }
}

unsafe extern "C" fn on_list(_: Ptr, menu: Ptr, _: Ptr, area: *const Area, _: Ptr) -> c_int {
    unsafe extern "C" fn closed(menu: Ptr, _: Ptr) {
        if let Some((gtk, shown)) = both().filter(|(_, shown)| shown.list.get() == menu) {
            shown.list.set(std::ptr::null_mut());
            emit("LIST");
            unsafe { (gtk.g_object_unref)(menu) };
        }
    }
    let Some((gtk, shown)) = both() else { return 0 };
    let mut line = String::new();
    unsafe {
        let area = &*area;
        line += &format!("LIST {} {} {} {}", area.x, area.y, area.width, area.height);
        for n in 0..(gtk.webkit_option_menu_get_n_items)(menu) {
            let entry = (gtk.webkit_option_menu_get_item)(menu, n);
            let is = [gtk.webkit_option_menu_item_is_selected, gtk.webkit_option_menu_item_is_enabled, gtk.webkit_option_menu_item_is_group_child, gtk.webkit_option_menu_item_is_group_label];
            let kind: c_int = is.iter().enumerate().map(|(bit, is)| c_int::from(is(entry) != 0) << bit).sum();
            let label = (gtk.webkit_option_menu_item_get_label)(entry);
            let label = if label.is_null() { String::new() } else { CStr::from_ptr(label).to_string_lossy().into_owned() };
            line += &format!("\t{kind} {}", escaped(&label));
        }
        shown.list.set((gtk.g_object_ref)(menu));
        connect(menu, c"close", closed as *const c_void, std::ptr::null_mut());
    }
    emit(&line);
    1
}

/// The app draws the menu, with the entries that Steam's client has.
unsafe extern "C" fn on_menu(_: Ptr, _: Ptr, _: Ptr, hit: Ptr, _: Ptr) -> c_int {
    let Some((gtk, shown)) = both() else { return 0 };
    let (selection, field, link) = unsafe {
        ((gtk.webkit_hit_test_result_context_is_selection)(hit), (gtk.webkit_hit_test_result_context_is_editable)(hit), uri_to_string((gtk.webkit_hit_test_result_get_link_uri)(hit)))
    };
    let (x, y) = shown.at.get();
    emit(&format!("MENU {x} {y} {}\t{}", c_int::from(selection != 0) | c_int::from(field != 0) << 1, link.unwrap_or_default()));
    1
}

/// The page waits until the app has answered.
unsafe extern "C" fn on_question(_: Ptr, dialog: Ptr, _: Ptr) -> c_int {
    let Some((gtk, shown)) = both() else { return 0 };
    let read = |text: Str| if text.is_null() { String::new() } else { escaped(&unsafe { CStr::from_ptr(text) }.to_string_lossy()) };
    unsafe {
        let (kind, asks_for_text) = ((gtk.webkit_script_dialog_get_dialog_type)(dialog), 2);
        let there = if kind == asks_for_text { read((gtk.webkit_script_dialog_prompt_get_default_text)(dialog)) } else { String::new() };
        shown.question.set((gtk.webkit_script_dialog_ref)(dialog));
        emit(&format!("ASK {kind}\t{}\t{there}", read((gtk.webkit_script_dialog_get_message)(dialog))));
    }
    1
}

/// The app says so in place of WebKit's own page. Not when a load only gave way
/// to another one, or when the address went to the app.
unsafe extern "C" fn on_lost(_: Ptr, _event: c_int, url: Str, error: *const [c_int; 2], _: Ptr) -> c_int {
    let (cancelled, gave_way) = (302, 102);
    // A `GError` begins with its domain and its code.
    if ![cancelled, gave_way].contains(&unsafe { (*error)[1] })
        && let Some(url) = uri_to_string(url)
        && let Some((_, shown)) = both()
    {
        emit(&format!("LOST {url}"));
        // The app has its own step for an address that it has asked for.
        if shown.page.asked.borrow().is_none() {
            emit(&format!("STEP {}\t{url}", shown.page.at.borrow()));
        }
        pages::settle(shown.page, "SHOWN");
    }
    1
}

/// A page was put into the history, after the one that shows. Also when a script
/// only says so. The app has a step of its own for what it has asked for.
unsafe extern "C" fn on_history(_: Ptr, added: Ptr, _: Ptr, page: &Page) {
    if let Some((_, shown)) = both().filter(|_| !added.is_null() && page.asked.borrow().is_none() && !pages::is_notice(page)) {
        shown.step.replace(Some(page.at.borrow().clone()));
    }
}

/// The most places of a text that are found.
const FOUND: c_uint = 1000;

/// WebKit says a very high number when there are more.
unsafe extern "C" fn on_found(_: Ptr, count: c_uint, _: Ptr) {
    emit(&format!("FOUND {}", count.min(FOUND)));
}

unsafe extern "C" fn on_not_found(_: Ptr, _: Ptr) {
    emit("FOUND 0");
}

/// What wants the whole screen fills the page. The app shows that on the whole screen.
unsafe extern "C" fn on_full(_: Ptr, _: Ptr) -> c_int {
    fill(true)
}

unsafe extern "C" fn on_not_full(_: Ptr, _: Ptr) -> c_int {
    fill(false)
}

fn fill(on: bool) -> c_int {
    if let Some((_, shown)) = both() {
        shown.full.set(on);
    }
    emit(if on { "FULL 1" } else { "FULL 0" });
    1
}

/// The process that draws the page has ended. True when that is all: from the
/// whole screen WebKit does not find back, and no page of this view fills the
/// screen again. So the app starts another helper.
pub(super) fn crashed(page: &Page) -> bool {
    let Some((gtk, shown)) = both().filter(|(_, shown)| std::ptr::eq(shown.page, page) && shown.full.get()) else { return false };
    emit("AGAIN");
    leave(gtk, shown);
    true
}

// ---------- the input method of the desktop, which the app talks to ----------

unsafe extern "C" fn input_class(class: Ptr, _: Ptr) {
    let class = unsafe { &mut *class.cast::<InputClass>() };
    class.get_preedit = get_preedit;
    class.notify_focus_out = on_field_left;
    class.notify_cursor_area = on_caret;
}

unsafe extern "C" fn get_preedit(_: Ptr, text: *mut *mut c_char, underlines: *mut Ptr, cursor: *mut c_uint) {
    let Some((gtk, shown)) = both() else { return };
    let preedit = shown.preedit.borrow();
    unsafe {
        if !text.is_null() {
            *text = (gtk.g_strdup)(preedit.0.as_ptr());
        }
        if !underlines.is_null() {
            let all = preedit.0.to_string_lossy().chars().count() as c_uint;
            *underlines = (gtk.g_list_append)(std::ptr::null_mut(), (gtk.webkit_input_method_underline_new)(0, all));
        }
        if !cursor.is_null() {
            *cursor = preedit.1;
        }
    }
}

unsafe extern "C" fn on_caret(input: Ptr, x: c_int, y: c_int, width: c_int, height: c_int) {
    let password = 6;
    let secret = both().is_some_and(|(gtk, _)| unsafe { (gtk.webkit_input_method_context_get_input_purpose)(input) } == password);
    emit(&format!("CARET {x} {y} {width} {height} {}", c_int::from(secret)));
}

unsafe extern "C" fn on_field_left(_: Ptr) {
    emit("CARET");
}

fn compose(shown: &Shown, text: CString, cursor: c_uint) {
    let Some(hidden) = hidden() else { return };
    let tell = |signal: &CStr| unsafe { (hidden.varied.g_signal_emit_by_name)(shown.input, signal.as_ptr()) };
    let (was, is) = (!shown.preedit.borrow().0.is_empty(), !text.is_empty());
    shown.preedit.replace((text, cursor));
    if is && !was {
        tell(c"preedit-started");
    }
    if is || was {
        tell(c"preedit-changed");
    }
    if was && !is {
        tell(c"preedit-finished");
    }
}

// ---------- the clipboard, which only the window with the keyboard may fill ----------

/// The page copies when its own process gets to it. Look for that for a second.
fn look_for_copy(shown: &Shown) {
    unsafe extern "C" fn look(_: Ptr) -> c_int {
        let Some((gtk, shown)) = both() else { return 0 };
        let left = shown.looks.get() - 1;
        let clipboard = unsafe { (gtk.gdk_atom_intern)(c"CLIPBOARD".as_ptr(), 0) };
        if !unsafe { (gtk.gdk_selection_owner_get)(clipboard) }.is_null() {
            unsafe { (gtk.gtk_clipboard_request_text)(own_clipboard(), copied, std::ptr::null_mut()) };
            shown.looks.set(0);
        } else {
            shown.looks.set(left);
            let selected = if left == 0 { shown.selected.take() } else { String::new() };
            if !selected.is_empty() {
                emit(&format!("COPIED {}", escaped(&selected)));
            }
        }
        (shown.looks.get() > 0) as c_int
    }
    /// The app gets the text, so the next one that the page copies can be told from it.
    unsafe extern "C" fn copied(clipboard: Ptr, text: Str, _: Ptr) {
        let Some((gtk, shown)) = both().filter(|_| !text.is_null()) else { return };
        let text = unsafe { CStr::from_ptr(text) }.to_string_lossy().into_owned();
        shown.selected.take();
        unsafe {
            (gtk.gtk_clipboard_clear)(clipboard);
            (gtk.gdk_display_sync)((api().gdk_display_get_default)());
        }
        emit(&format!("COPIED {}", escaped(&text)));
    }
    if shown.looks.replace(10) == 0 {
        let look: Later = look;
        unsafe { (api().g_timeout_add)(100, look, std::ptr::null_mut()) };
    }
}

fn own_clipboard() -> Ptr {
    unsafe { (api().gtk_clipboard_get_default)((api().gdk_display_get_default)()) }
}

/// Some desktops drop what a window without the keyboard puts on the clipboard,
/// so the page is asked for its selection first. It keeps a password to itself.
const SELECTION: &str = "(() => {
    const field = document.activeElement;
    if (field && field.type == 'password') return '';
    if (field && field.selectionStart != null) return field.value.slice(field.selectionStart, field.selectionEnd);
    return String(getSelection());
})()";

fn copy(shown: &Shown, cut: bool) {
    unsafe extern "C" fn copy(view: Ptr, answer: Ptr, _: Ptr) {
        unsafe { finish(view, answer, c"Copy") };
    }
    unsafe extern "C" fn cut_out(view: Ptr, answer: Ptr, _: Ptr) {
        unsafe { finish(view, answer, c"Cut") };
    }
    unsafe fn finish(view: Ptr, answer: Ptr, command: &CStr) {
        let selected = unsafe { answer_of(view, answer) }.unwrap_or_default();
        if let Some((gtk, shown)) = both() {
            shown.selected.replace(selected);
            unsafe { (gtk.webkit_web_view_execute_editing_command)(view, command.as_ptr()) };
            look_for_copy(shown);
        }
    }
    ask(shown, SELECTION, if cut { cut_out } else { copy });
}

/// Paste a text the way a browser does: the page hears of it first and may put
/// it in by itself, as Steam's fields for a code do. WebKit would take the text
/// from the clipboard of the desktop, and that belongs to the app.
/// shortcut: a frame of another site only gets the text, until WebKit can paste a given one.
const PASTE: &str = "(text => {
    let page = document, at = page.activeElement;
    for (;;) {
        const frame = at && at.contentDocument;
        if (frame) [page, at] = [frame, frame.activeElement];
        else if (at && at.shadowRoot && at.shadowRoot.activeElement) at = at.shadowRoot.activeElement;
        else break;
    }
    if (at && at.localName == 'iframe') return 'elsewhere';
    const data = new DataTransfer();
    data.setData('text/plain', text);
    const event = new ClipboardEvent('paste', { clipboardData: data, bubbles: true, cancelable: true, composed: true });
    if (!(at || page).dispatchEvent(event)) return 'done';
    // Outside of a field the end of a line is no letter.
    (at && at.isContentEditable ? text.split('\\n') : [text]).forEach((line, n) => {
        if (n) page.execCommand('insertParagraph');
        page.execCommand('insertText', false, line);
    });
    return 'done';
})";

fn paste(shown: &Shown, text: String) {
    unsafe extern "C" fn pasted(view: Ptr, answer: Ptr, _: Ptr) {
        let done = unsafe { answer_of(view, answer) }.is_some_and(|answer| answer == "done");
        if let Some((gtk, shown)) = both() {
            let text = shown.pasted.take();
            if !done {
                unsafe { (gtk.webkit_web_view_execute_editing_command_with_argument)(view, c"InsertText".as_ptr(), text.as_ptr()) };
            }
        }
    }
    // A text as Rust writes it for debugging is one of JavaScript as well.
    ask(shown, &format!("{PASTE}({text:?})"), pasted);
    shown.pasted.replace(CString::new(text).unwrap_or_default());
}

// ---------- while the app shows something else ----------

/// The cookies that the next helper gets, because they only say how to show the
/// pages: the answer to the question about cookies, and the age. Nothing else
/// of a session outlives it.
const KEPT: [&str; 4] = ["cookieSettings", "birthtime", "lastagecheckage", "wants_mature_content"];

/// Tell the cookies in [`KEPT`], then close the page.
fn leave(gtk: &Extra, shown: &Shown) {
    unsafe extern "C" fn told(manager: Ptr, answer: Ptr, host: Ptr) {
        let Some((gtk, shown)) = both() else { return };
        let host = unsafe { Box::from_raw(host.cast::<String>()) };
        let read = |text: Str| unsafe { CStr::from_ptr(text) }.to_string_lossy();
        unsafe {
            let cookies = (gtk.webkit_cookie_manager_get_cookies_finish)(manager, answer, std::ptr::null_mut());
            for cookie in (0..).map(|n| (gtk.g_list_nth_data)(cookies, n)).take_while(|cookie| !cookie.is_null()) {
                let name = read((gtk.soup_cookie_get_name)(cookie));
                if KEPT.contains(&&*name) {
                    emit(&format!("KEPT {host} {name} {}", read((gtk.soup_cookie_get_value)(cookie))));
                }
                (api().soup_cookie_free)(cookie);
            }
            (gtk.g_list_free)(cookies);
        }
        shown.leaves.set(shown.leaves.get() - 1);
        if shown.leaves.get() == 0 {
            unsafe { pages::on_close(shown.page.view, shown.page) };
        }
    }
    let (hosts, cookies) = pages::hosts_and_cookies();
    if shown.leaves.get() > 0 {
        return;
    }
    shown.leaves.set(hosts.len());
    for host in hosts {
        let url = CString::new(format!("https://{host}/")).unwrap_or_default();
        unsafe { (gtk.webkit_cookie_manager_get_cookies)(cookies, url.as_ptr(), std::ptr::null_mut(), told, Box::into_raw(Box::new(host)).cast()) };
    }
}

/// WebKit pauses the scripts and videos of a page whose window is hidden.
fn show(gtk: &Extra, shown: &Shown, on: bool) {
    /// Seconds between two looks at the memory.
    const TURN: u32 = 10;
    unsafe extern "C" fn away(_: Ptr) -> c_int {
        let Some((gtk, shown)) = both() else { return 0 };
        shown.turns.set(shown.turns.get() + 1);
        if shown.turns.get() * TURN < 10 * 60 && !memory_is_short() {
            return 1;
        }
        shown.away.set(0);
        // The app may show the page again at this moment.
        emit("AGAIN");
        leave(gtk, shown);
        0
    }
    match (on, shown.away.get()) {
        (true, 0) => {}
        (true, timer) => unsafe {
            (gtk.g_source_remove)(timer);
            shown.away.set(0);
            (gtk.gtk_widget_show)(shown.window);
        },
        (false, 0) => unsafe {
            (gtk.gtk_widget_hide)(shown.window);
            shown.turns.set(0);
            shown.away.set((api().g_timeout_add)(TURN * 1000, away, std::ptr::null_mut()));
        },
        (false, _) => {}
    }
}

/// Less than 2 GB are left for all programs.
fn memory_is_short() -> bool {
    let read = std::fs::read_to_string("/proc/meminfo").unwrap_or_default();
    available(&read).is_some_and(|kilobytes| kilobytes < 2 << 20)
}

fn available(meminfo: &str) -> Option<u64> {
    meminfo.lines().find_map(|line| line.strip_prefix("MemAvailable:"))?.split_whitespace().next()?.parse().ok()
}

// ---------- what the app says ----------

/// To the nearest page that way with this address, as it was left. WebKit may
/// not have it any more: then it loads again.
fn go(gtk: &Extra, page: &Page, way: c_int, url: CString) {
    let api = api();
    let list = unsafe { (api.webkit_web_view_get_back_forward_list)(page.view) };
    let there = (1..).map(|n| unsafe { (gtk.webkit_back_forward_list_get_nth_item)(list, way * n) }).take_while(|item| !item.is_null());
    let there = there.into_iter().find(|item| uri_to_string(unsafe { (api.webkit_back_forward_list_item_get_uri)(*item) }).is_some_and(|at| at.as_bytes() == url.as_bytes()));
    page.acted.set(true);
    unsafe {
        if let Some(item) = there {
            (gtk.webkit_web_view_go_to_back_forward_list_item)(page.view, item);
        } else {
            (api.webkit_web_view_load_uri)(page.view, url.as_ptr());
            page.asked.replace(Some(url));
        }
    }
}

/// What a turn of the wheel by `notches` is for WebKit, which goes on by the size of
/// the page to the power of 2/3 for each, in whole pixels. Steam's client goes 100 points.
fn wheel(notches: f64, side: c_int, zoom: f64) -> f64 {
    notches * 100.0 * zoom / f64::from(side).powf(2.0 / 3.0).floor()
}

/// Send `widget` an event of this `kind`, filled in by `fill`. Not through the
/// main loop of GTK, which would put hints and menus of its own on the desktop.
unsafe fn send<T>(widget: Ptr, kind: c_int, device: Option<Ptr>, fill: impl FnOnce(&mut T)) {
    let Some((gtk, _)) = both() else { return };
    unsafe {
        let event = (gtk.gdk_event_new)(kind);
        fill(&mut *event.cast::<T>());
        if let Some(device) = device.filter(|device| !device.is_null()) {
            (gtk.gdk_event_set_device)(event, device);
        }
        // On X11 GTK asks for the pointer in the offscreen window, which has no window there.
        (gtk.gdk_error_trap_push)();
        (gtk.gtk_widget_event)(widget, event);
        (gtk.gdk_error_trap_pop_ignored)();
        (gtk.gdk_event_free)(event);
    }
}

fn key(gtk: &Extra, shown: &Shown, keyboard: Ptr, now: u32, keyval: c_uint, held: c_uint, down: bool) {
    let (press, release) = (8, 9);
    unsafe {
        let (mut keys, mut n) = (std::ptr::null_mut(), 0);
        let keymap = (gtk.gdk_keymap_get_for_display)((api().gdk_display_get_default)());
        let known = (gtk.gdk_keymap_get_entries_for_keyval)(keymap, keyval, &mut keys, &mut n) != 0 && n > 0;
        let code = if known { (*keys)[0] as u16 } else { 0 };
        (gtk.g_free)(keys.cast());
        let window = (gtk.g_object_ref)((gtk.gtk_widget_get_window)(shown.window));
        send(shown.window, if down { press } else { release }, Some(keyboard), |event: &mut KeyEvent| {
            (event.window, event.send_event, event.time, event.held, event.keyval, event.keycode) = (window, 1, now, held, keyval, code);
        });
    }
}

pub(super) fn on_line(line: Line) {
    let Some((gtk, shown)) = both() else { return EARLY.with(|early| early.borrow_mut().push(line)) };
    if shown.page.closed.get() {
        return;
    }
    let (api, page, view) = (api(), shown.page, shown.page.view);
    let (seat, now) = unsafe { ((gtk.gdk_display_get_default_seat)((api.gdk_display_get_default)()), ((gtk.g_get_monotonic_time)() / 1000) as u32) };
    let pointer = unsafe { (gtk.gdk_seat_get_pointer)(seat) };
    let keyboard = unsafe { (gtk.gdk_seat_get_keyboard)(seat) };
    // The event keeps it and lets it go.
    let window = || unsafe { (gtk.g_object_ref)((gtk.gtk_widget_get_window)(view)) };
    shown.still.set(0);
    thaw(gtk, shown);
    match line {
        Line::Size(width, height, zoom) => resize(gtk, shown, (width, height, zoom)),
        Line::Move(x, y, held) => {
            shown.at.set((x, y));
            let motion = 3;
            unsafe {
                send(view, motion, Some(pointer), |event: &mut PointerEvent| (event.window, event.time, event.x, event.y, event.held) = (window(), now, x, y, held));
                if (gtk.gtk_widget_get_has_tooltip)(view) != 0 {
                    on_hint(view, std::ptr::null_mut(), std::ptr::null_mut());
                }
            }
        }
        Line::Out => {
            let leave = 11;
            unsafe { send(view, leave, Some(pointer), |event: &mut CrossingEvent| (event.window, event.time, event.x, event.y) = (window(), now, -1.0, -1.0)) };
        }
        Line::Button { down, button, x, y, held } => {
            shown.at.set((x, y));
            let (press, release) = (4, 7);
            unsafe {
                send(view, if down { press } else { release }, Some(pointer), |event: &mut PointerEvent| {
                    (event.window, event.time, event.x, event.y, event.held, event.button) = (window(), now, x, y, held, button);
                });
            }
            if !down {
                look_for_copy(shown);
            }
        }
        Line::Wheel { x, y, right, down, held } => {
            let (scroll, smooth, (width, height), zoom) = (31, 4, shown.size.get(), shown.zoom.get());
            unsafe {
                send(view, scroll, Some(pointer), |event: &mut WheelEvent| {
                    (event.window, event.time, event.x, event.y, event.held) = (window(), now, x, y, held);
                    (event.direction, event.right, event.down) = (smooth, wheel(right, width, zoom), wheel(down, height, zoom));
                });
            }
        }
        Line::Key { down, keyval, held } => {
            key(gtk, shown, keyboard, now, keyval, held, down);
            look_for_copy(shown);
        }
        Line::Text(text) => {
            for c in text.chars() {
                let (enter, tab) = (0xff0d, 0xff09);
                let keyval = match c {
                    '\n' => enter,
                    '\t' => tab,
                    c => unsafe { (gtk.gdk_unicode_to_keyval)(c.into()) },
                };
                key(gtk, shown, keyboard, now, keyval, 0, true);
                key(gtk, shown, keyboard, now, keyval, 0, false);
            }
        }
        Line::Preedit(cursor, text) => compose(shown, text, cursor),
        Line::Commit(text) => {
            page.acted.set(true);
            if let Some(hidden) = hidden() {
                unsafe { (hidden.varied.g_signal_emit_by_name)(shown.input, c"committed".as_ptr(), text.as_ptr()) };
            }
            compose(shown, CString::default(), 0);
        }
        Line::Focus(on) => {
            let focus = 12;
            let window = unsafe { (gtk.g_object_ref)((gtk.gtk_widget_get_window)(shown.window)) };
            unsafe { send(shown.window, focus, Some(keyboard), |event: &mut FocusEvent| (event.window, event.on) = (window, on.into())) };
        }
        Line::Copy => copy(shown, false),
        Line::Cut => copy(shown, true),
        Line::Paste(text) => {
            page.acted.set(true);
            paste(shown, text);
        }
        Line::Go(way, url) => go(gtk, page, way, url),
        Line::Reload => unsafe { pages::on_reload(view, page) },
        Line::Find(text) => unsafe {
            let find = (gtk.webkit_web_view_get_find_controller)(view);
            let (any_case, from_the_top_again) = (1, 16);
            if text.is_empty() {
                (gtk.webkit_find_controller_search_finish)(find);
            } else {
                (gtk.webkit_find_controller_search)(find, text.as_ptr(), any_case | from_the_top_again, FOUND);
            }
        },
        Line::Seek(way) => unsafe {
            let find = (gtk.webkit_web_view_get_find_controller)(view);
            if way < 0 { (gtk.webkit_find_controller_search_previous)(find) } else { (gtk.webkit_find_controller_search_next)(find) }
        },
        Line::Pick(entry) => {
            let list = shown.list.get();
            if !list.is_null() {
                page.acted.set(true);
                unsafe {
                    if let Ok(entry) = c_uint::try_from(entry) {
                        (gtk.webkit_option_menu_activate_item)(list, entry);
                    }
                    (gtk.webkit_option_menu_close)(list);
                }
            }
        }
        Line::Answer(yes, text) => {
            let question = shown.question.replace(std::ptr::null_mut());
            if question.is_null() {
                return;
            }
            let (yes_or_no, asks_for_text, leave) = (1, 2, 3);
            unsafe {
                match (gtk.webkit_script_dialog_get_dialog_type)(question) {
                    kind if kind == yes_or_no || kind == leave => (gtk.webkit_script_dialog_confirm_set_confirmed)(question, yes.into()),
                    kind if kind == asks_for_text && yes => (gtk.webkit_script_dialog_prompt_set_text)(question, text.as_ptr()),
                    _ => {}
                }
                (gtk.webkit_script_dialog_close)(question);
                (gtk.webkit_script_dialog_unref)(question);
            }
        }
        Line::Taken => {
            shown.waits.set(false);
            send_pixels();
        }
        Line::Show(on) => show(gtk, shown, on),
        Line::Leave => leave(gtk, shown),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_lines_about_a_page_without_a_window() {
        for (line, meaning) in [
            ("SIZE 1266 1240 1.25", Line::Size(1266, 1240, 1.25)),
            ("MOVE 10.5 20 256", Line::Move(10.5, 20.0, 256)),
            ("PRESS 1 10 20 0", Line::Button { down: true, button: 1, x: 10.0, y: 20.0, held: 0 }),
            ("RELEASE 3 10 20 1024", Line::Button { down: false, button: 3, x: 10.0, y: 20.0, held: 1024 }),
            ("WHEEL 10 20 0 -1.5 4", Line::Wheel { x: 10.0, y: 20.0, right: 0.0, down: -1.5, held: 4 }),
            ("KEY 1 65293 0", Line::Key { down: true, keyval: 65293, held: 0 }),
            ("TEXT  é", Line::Text(" é".into())),
            ("PREEDIT 1 に ほ", Line::Preedit(1, c"に ほ".into())),
            ("PREEDIT 0 ", Line::Preedit(0, c"".into())),
            (r"PASTE one\ntwo\\n", Line::Paste("one\ntwo\\n".into())),
            ("FOCUS 0", Line::Focus(false)),
            ("GO -1 https://steamcommunity.com/", Line::Go(-1, c"https://steamcommunity.com/".into())),
            ("FIND two words", Line::Find(c"two words".into())),
            ("FIND ", Line::Find(c"".into())),
            ("SEEK 1", Line::Seek(1)),
            ("PICK -1", Line::Pick(-1)),
            ("ANSWER 1 a b", Line::Answer(true, c"a b".into())),
            ("ANSWER 0 ", Line::Answer(false, c"".into())),
            ("TAKEN", Line::Taken),
            ("SHOW 0", Line::Show(false)),
            ("LEAVE", Line::Leave),
        ] {
            assert_eq!(parse(line).as_ref(), Some(&meaning), "{line}");
        }
        for bad in ["", "SIZE 0 10 1", "SIZE 10 9000 1", "SIZE 10 10 0", "SIZE 10 10 NaN", "SIZE 10 10", "MOVE 1", "PRESS 1 2 3", "KEY 1", "PREEDIT x y", "COMMIT a\0b", "GO -1", "GO 0 x", "PICK", "LOAD x"] {
            assert_eq!(parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_text_goes_on_one_line_and_comes_back() {
        for text in ["", "plain", "a\nb\tc", r"C:\new\table", "\\", "日本\n"] {
            let line = escaped(text);
            assert!(!line.contains(['\n', '\t']), "{line}");
            assert_eq!(plain(&line), text);
        }
        assert_eq!(plain("end\\"), "end");
    }

    #[test]
    fn a_notch_of_the_wheel_is_100_points_at_any_height() {
        // What WebKit makes of one, as it was measured.
        for (height, step) in [(656, 75.0), (1240, 115.0), (1290, 118.0)] {
            assert!((wheel(1.0, height, 1.0) * step - 100.0).abs() < 0.01, "{height}");
        }
        assert!((wheel(-2.0, 1240, 1.5) * 115.0 + 300.0).abs() < 0.01);
    }

    #[test]
    fn reads_how_much_memory_is_left() {
        assert_eq!(available("MemTotal:       32698116 kB\nMemFree:  1 kB\nMemAvailable:   23434120 kB\n"), Some(23_434_120));
        assert_eq!(available(""), None);
    }

    #[test]
    fn a_picture_has_what_changed_and_no_more_than_the_page() {
        let area = |x, y, width, height| Area { x, y, width, height };
        assert_eq!(area(10, 10, 5, 5).and(area(0, 12, 4, 20)), area(0, 10, 15, 22));
        assert_eq!(area(-5, 90, 20, 20).on((100, 100)), Some(area(0, 90, 15, 10)));
        assert_eq!(area(100, 0, 5, 5).on((100, 100)), None);

        // A page of 4 by 3, of which the last two lines without the first column were drawn.
        let mut page = vec![0; 4 * 3 * 4];
        let drawn = area(1, 1, 3, 2);
        let mut rows = [[0; 12]; 2];
        assert_eq!(news(&mut page, 4, drawn, |y| &rows[y]), None);
        rows[1][5] = 7;
        assert_eq!(news(&mut page, 4, drawn, |y| &rows[y]), Some(area(2, 2, 1, 1)));
        assert_eq!(page.iter().position(|byte| *byte == 7), Some((2 * 4 + 2) * 4 + 1));
        rows[0][11] = 1;
        rows[1][0] = 1;
        assert_eq!(news(&mut page, 4, drawn, |y| &rows[y]), Some(drawn));

        let mut out = Vec::new();
        rgba(&[0x80112233_u32.to_ne_bytes(), 0xff000001_u32.to_ne_bytes()].concat(), &mut out);
        assert_eq!(out, [0x11, 0x22, 0x33, 0xff, 0, 0, 1, 0xff]);
    }
}
