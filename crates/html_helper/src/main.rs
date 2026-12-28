//! On-demand interactive webview helper for `ISteamHTMLSurface::LoadURL`.
//!
//! - Linux: dynamically loads system `libwebkit2gtk-4.1.so.0` (or `4.0`) +
//!   `libgtk-3.so.0` via `dlopen` so Aurora has zero hard WebKit/GTK link deps
//!   and only loads WebKit when a game actually calls `LoadURL`.
//! - Windows: uses the OS-built-in Edge WebView2 runtime via `wry` + `tao`.
//!
//! Line protocol over stdin / stdout (UTF-8):
//!   stdin  <- `LOAD <url>` | `SIZE <w> <h>` | `CLOSE`
//!   stdout -> `READY` | `START <0|1> <url>` | `URL <0|1> <url>` | `FINISHED <url>` | `CLOSED`
//!
//! `aurora-html-helper --pages` is for Aurora itself instead: see `pages.rs`.

#[cfg(target_os = "linux")]
mod hidden;
#[cfg(target_os = "linux")]
mod pages;

use std::io::{self, Write};

fn emit(line: &str) {
    let mut out = io::stdout().lock();
    let _ = writeln!(out, "{line}");
    let _ = out.flush();
}

#[derive(Debug, Clone)]
enum Cmd {
    Load(String),
    Size(i32, i32),
    Close,
}

fn parse_cmd(line: &str) -> Option<Cmd> {
    let line = line.trim_end_matches(['\r', '\n']);
    if let Some(url) = line.strip_prefix("LOAD ") {
        let url = url.trim();
        if !url.is_empty() {
            return Some(Cmd::Load(url.to_string()));
        }
    } else if let Some(rest) = line.strip_prefix("SIZE ") {
        let mut parts = rest.split_whitespace();
        let w = parts.next()?.parse::<i32>().ok()?;
        let h = parts.next()?.parse::<i32>().ok()?;
        if w > 0 && h > 0 {
            return Some(Cmd::Size(w.clamp(320, 3840), h.clamp(240, 2160)));
        }
    } else if line == "CLOSE" {
        return Some(Cmd::Close);
    }
    None
}

struct Args {
    title: String,
    width: i32,
    height: i32,
    initial_url: Option<String>,
}

fn parse_args() -> Args {
    let mut title = "Aurora Sign In".to_string();
    let mut width = 700;
    let mut height = 720;
    let mut initial_url = None;

    let mut it = std::env::args().skip(1);
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--title" => {
                if let Some(v) = it.next() {
                    title = v;
                }
            }
            "--width" => {
                if let Some(v) = it.next().and_then(|s| s.parse::<i32>().ok()) {
                    width = v.clamp(320, 3840);
                }
            }
            "--height" => {
                if let Some(v) = it.next().and_then(|s| s.parse::<i32>().ok()) {
                    height = v.clamp(240, 2160);
                }
            }
            "--url" => {
                initial_url = it.next();
            }
            _ => {}
        }
    }
    Args { title, width, height, initial_url }
}

fn main() {
    if std::env::args().nth(1).as_deref() == Some("--pages") {
        #[cfg(target_os = "linux")]
        pages::run(picture_file());
        // The app reads this as "no window" and opens its browser.
        return emit("CLOSED");
    }
    let args = parse_args();
    #[cfg(target_os = "linux")]
    linux::run(args);
    #[cfg(windows)]
    windows_webview::run(args);
    #[cfg(not(any(target_os = "linux", windows)))]
    {
        let _ = args;
        emit("CLOSED");
    }
}

/// The file of `--hidden <number>`, which this process got from the app.
#[cfg(target_os = "linux")]
fn picture_file() -> Option<std::fs::File> {
    use std::os::fd::FromRawFd;
    let mut args = std::env::args().skip(2);
    let number = args.find(|arg| arg == "--hidden").and_then(|_| args.next())?.parse().ok()?;
    // Nothing else in this process knows the number. The programs that WebKit starts
    // inherit that one, but not a copy.
    unsafe { std::fs::File::from_raw_fd(number) }.try_clone().ok()
}

#[cfg(target_os = "linux")]
mod linux {
    use super::*;
    use std::ffi::{CStr, CString, c_char, c_int, c_ulong, c_void};
    use std::io::BufRead;
    use std::sync::OnceLock;

    const RTLD_LAZY: c_int = 1;
    const RTLD_GLOBAL: c_int = 0x100;
    const GTK_WINDOW_TOPLEVEL: c_int = 0;
    const WEBKIT_POLICY_DECISION_TYPE_NAVIGATION_ACTION: c_int = 0;
    const WEBKIT_POLICY_DECISION_TYPE_NEW_WINDOW_ACTION: c_int = 1;
    const WEBKIT_LOAD_REDIRECTED: c_int = 1;
    const WEBKIT_LOAD_FINISHED: c_int = 3;

    unsafe extern "C" {
        fn dlopen(filename: *const c_char, flags: c_int) -> *mut c_void;
        fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
    }

    type GIdleAddFn = unsafe extern "C" fn(unsafe extern "C" fn(*mut c_void) -> c_int, *mut c_void) -> u32;
    type GSignalConnectDataFn = unsafe extern "C" fn(
        *mut c_void,
        *const c_char,
        *const c_void,
        *mut c_void,
        *const c_void,
        c_int,
    ) -> c_ulong;

    type GtkInitCheckFn = unsafe extern "C" fn(*mut c_int, *mut *mut *mut c_char) -> c_int;
    type GtkWindowNewFn = unsafe extern "C" fn(c_int) -> *mut c_void;
    type GtkWindowSetTitleFn = unsafe extern "C" fn(*mut c_void, *const c_char);
    type GtkWindowSetDefaultSizeFn = unsafe extern "C" fn(*mut c_void, c_int, c_int);
    type GtkWindowResizeFn = unsafe extern "C" fn(*mut c_void, c_int, c_int);
    type GtkContainerAddFn = unsafe extern "C" fn(*mut c_void, *mut c_void);
    type GtkWidgetShowAllFn = unsafe extern "C" fn(*mut c_void);
    type GtkWidgetDestroyFn = unsafe extern "C" fn(*mut c_void);
    type GtkMainFn = unsafe extern "C" fn();
    type GtkMainQuitFn = unsafe extern "C" fn();

    type WebkitWebViewNewFn = unsafe extern "C" fn() -> *mut c_void;
    type WebkitWebViewLoadUriFn = unsafe extern "C" fn(*mut c_void, *const c_char);
    type WebkitWebViewGetUriFn = unsafe extern "C" fn(*mut c_void) -> *const c_char;
    type WebkitNavDecisionGetActionFn = unsafe extern "C" fn(*mut c_void) -> *mut c_void;
    type WebkitNavActionGetRequestFn = unsafe extern "C" fn(*mut c_void) -> *mut c_void;
    type WebkitUriRequestGetUriFn = unsafe extern "C" fn(*mut c_void) -> *const c_char;

    struct Api {
        g_idle_add: GIdleAddFn,
        g_signal_connect_data: GSignalConnectDataFn,
        gtk_init_check: GtkInitCheckFn,
        gtk_window_new: GtkWindowNewFn,
        gtk_window_set_title: GtkWindowSetTitleFn,
        gtk_window_set_default_size: GtkWindowSetDefaultSizeFn,
        gtk_window_resize: GtkWindowResizeFn,
        gtk_container_add: GtkContainerAddFn,
        gtk_widget_show_all: GtkWidgetShowAllFn,
        gtk_widget_destroy: GtkWidgetDestroyFn,
        gtk_main: GtkMainFn,
        gtk_main_quit: GtkMainQuitFn,
        webkit_web_view_new: WebkitWebViewNewFn,
        webkit_web_view_load_uri: WebkitWebViewLoadUriFn,
        webkit_web_view_get_uri: WebkitWebViewGetUriFn,
        webkit_nav_decision_get_action: WebkitNavDecisionGetActionFn,
        webkit_nav_action_get_request: WebkitNavActionGetRequestFn,
        webkit_uri_request_get_uri: WebkitUriRequestGetUriFn,
    }

    static API: OnceLock<Api> = OnceLock::new();

    struct UiPtrs {
        window: usize,
        webview: usize,
    }
    static UI: OnceLock<UiPtrs> = OnceLock::new();

    unsafe fn open_any(names: &[&CStr]) -> *mut c_void {
        for name in names {
            let h = unsafe { dlopen(name.as_ptr(), RTLD_LAZY | RTLD_GLOBAL) };
            if !h.is_null() {
                return h;
            }
        }
        std::ptr::null_mut()
    }

    /// The installed WebKitGTK for GTK 3.
    pub(super) unsafe fn open_webkit() -> *mut c_void {
        unsafe {
            open_any(&[
                c"libwebkit2gtk-4.1.so.0",
                c"libwebkit2gtk-4.1.so",
                c"libwebkit2gtk-4.0.so.37",
                c"libwebkit2gtk-4.0.so",
            ])
        }
    }

    pub(super) unsafe fn sym<T>(handle: *mut c_void, name: &CStr) -> Option<T> {
        let p = unsafe { dlsym(handle, name.as_ptr()) };
        if p.is_null() {
            None
        } else {
            Some(unsafe { std::mem::transmute_copy(&p) })
        }
    }

    fn load_api() -> Option<Api> {
        unsafe {
            let glib = open_any(&[c"libglib-2.0.so.0", c"libglib-2.0.so"]);
            let gobj = open_any(&[c"libgobject-2.0.so.0", c"libgobject-2.0.so"]);
            let gtk = open_any(&[c"libgtk-3.so.0", c"libgtk-3.so"]);
            let wk = open_webkit();
            if glib.is_null() || gobj.is_null() || gtk.is_null() || wk.is_null() {
                return None;
            }
            Some(Api {
                g_idle_add: sym(glib, c"g_idle_add")?,
                g_signal_connect_data: sym(gobj, c"g_signal_connect_data")?,
                gtk_init_check: sym(gtk, c"gtk_init_check")?,
                gtk_window_new: sym(gtk, c"gtk_window_new")?,
                gtk_window_set_title: sym(gtk, c"gtk_window_set_title")?,
                gtk_window_set_default_size: sym(gtk, c"gtk_window_set_default_size")?,
                gtk_window_resize: sym(gtk, c"gtk_window_resize")?,
                gtk_container_add: sym(gtk, c"gtk_container_add")?,
                gtk_widget_show_all: sym(gtk, c"gtk_widget_show_all")?,
                gtk_widget_destroy: sym(gtk, c"gtk_widget_destroy")?,
                gtk_main: sym(gtk, c"gtk_main")?,
                gtk_main_quit: sym(gtk, c"gtk_main_quit")?,
                webkit_web_view_new: sym(wk, c"webkit_web_view_new")?,
                webkit_web_view_load_uri: sym(wk, c"webkit_web_view_load_uri")?,
                webkit_web_view_get_uri: sym(wk, c"webkit_web_view_get_uri")?,
                webkit_nav_decision_get_action: sym(wk, c"webkit_navigation_policy_decision_get_navigation_action")?,
                webkit_nav_action_get_request: sym(wk, c"webkit_navigation_action_get_request")?,
                webkit_uri_request_get_uri: sym(wk, c"webkit_uri_request_get_uri")?,
            })
        }
    }

    pub(super) fn uri_to_string(ptr: *const c_char) -> Option<String> {
        if ptr.is_null() {
            return None;
        }
        unsafe { CStr::from_ptr(ptr) }
            .to_str()
            .ok()
            .map(|s| s.replace(['\r', '\n'], ""))
            .filter(|s| !s.is_empty())
    }

    unsafe extern "C" fn on_decide_policy(
        webview: *mut c_void,
        decision: *mut c_void,
        decision_type: c_int,
        _user_data: *mut c_void,
    ) -> c_int {
        let Some(api) = API.get() else { return 0 };
        if decision_type == WEBKIT_POLICY_DECISION_TYPE_NAVIGATION_ACTION
            || decision_type == WEBKIT_POLICY_DECISION_TYPE_NEW_WINDOW_ACTION
        {
            let action = unsafe { (api.webkit_nav_decision_get_action)(decision) };
            if !action.is_null() {
                let req = unsafe { (api.webkit_nav_action_get_request)(action) };
                if !req.is_null() {
                    if let Some(url) = uri_to_string(unsafe { (api.webkit_uri_request_get_uri)(req) }) {
                        emit(&format!("START 0 {url}"));
                        if decision_type == WEBKIT_POLICY_DECISION_TYPE_NEW_WINDOW_ACTION {
                            if let Ok(c_url) = CString::new(url) {
                                unsafe { (api.webkit_web_view_load_uri)(webview, c_url.as_ptr()) };
                                return 1;
                            }
                        }
                    }
                }
            }
        }
        0
    }

    unsafe extern "C" fn on_notify_uri(webview: *mut c_void, _pspec: *mut c_void, _user_data: *mut c_void) {
        let Some(api) = API.get() else { return };
        if let Some(url) = uri_to_string(unsafe { (api.webkit_web_view_get_uri)(webview) }) {
            emit(&format!("URL 0 {url}"));
        }
    }

    unsafe extern "C" fn on_load_changed(webview: *mut c_void, load_event: c_int, _user_data: *mut c_void) {
        let Some(api) = API.get() else { return };
        let Some(url) = uri_to_string(unsafe { (api.webkit_web_view_get_uri)(webview) }) else {
            return;
        };
        if load_event == WEBKIT_LOAD_REDIRECTED {
            emit(&format!("URL 1 {url}"));
        } else if load_event == WEBKIT_LOAD_FINISHED {
            emit(&format!("FINISHED {url}"));
        }
    }

    unsafe extern "C" fn on_destroy(_widget: *mut c_void, _user_data: *mut c_void) {
        emit("CLOSED");
        if let Some(api) = API.get() {
            unsafe { (api.gtk_main_quit)() };
        }
    }

    unsafe extern "C" fn handle_cmd_on_main(data: *mut c_void) -> c_int {
        let cmd = unsafe { Box::from_raw(data.cast::<Cmd>()) };
        let (Some(api), Some(ui)) = (API.get(), UI.get()) else {
            return 0;
        };
        let window = ui.window as *mut c_void;
        let webview = ui.webview as *mut c_void;
        match *cmd {
            Cmd::Load(url) => {
                if let Ok(c_url) = CString::new(url) {
                    unsafe {
                        (api.webkit_web_view_load_uri)(webview, c_url.as_ptr());
                        (api.gtk_widget_show_all)(window);
                    }
                }
            }
            Cmd::Size(w, h) => unsafe {
                (api.gtk_window_resize)(window, w, h);
            },
            Cmd::Close => unsafe {
                (api.gtk_widget_destroy)(window);
            },
        }
        0 // G_SOURCE_REMOVE
    }

    pub fn run(args: Args) {
        let Some(api) = load_api() else {
            eprintln!("aurora-html-helper: WebKit2GTK / GTK3 not available");
            emit("CLOSED");
            return;
        };
        let _ = API.set(api);
        let api = API.get().unwrap();

        let mut argc: c_int = 0;
        let mut argv: *mut *mut c_char = std::ptr::null_mut();
        if unsafe { (api.gtk_init_check)(&mut argc, &mut argv) } == 0 {
            eprintln!("aurora-html-helper: gtk_init_check failed (no display?)");
            emit("CLOSED");
            return;
        }

        let window = unsafe { (api.gtk_window_new)(GTK_WINDOW_TOPLEVEL) };
        let webview = unsafe { (api.webkit_web_view_new)() };
        if window.is_null() || webview.is_null() {
            emit("CLOSED");
            return;
        }

        let _ = UI.set(UiPtrs { window: window as usize, webview: webview as usize });

        if let Ok(title) = CString::new(args.title) {
            unsafe { (api.gtk_window_set_title)(window, title.as_ptr()) };
        }
        unsafe {
            (api.gtk_window_set_default_size)(window, args.width, args.height);
            (api.gtk_container_add)(window, webview);
            (api.g_signal_connect_data)(
                webview,
                c"decide-policy".as_ptr(),
                on_decide_policy as *const c_void,
                std::ptr::null_mut(),
                std::ptr::null(),
                0,
            );
            (api.g_signal_connect_data)(
                webview,
                c"notify::uri".as_ptr(),
                on_notify_uri as *const c_void,
                std::ptr::null_mut(),
                std::ptr::null(),
                0,
            );
            (api.g_signal_connect_data)(
                webview,
                c"load-changed".as_ptr(),
                on_load_changed as *const c_void,
                std::ptr::null_mut(),
                std::ptr::null(),
                0,
            );
            (api.g_signal_connect_data)(
                window,
                c"destroy".as_ptr(),
                on_destroy as *const c_void,
                std::ptr::null_mut(),
                std::ptr::null(),
                0,
            );
            if let Some(url) = args.initial_url {
                if let Ok(c_url) = CString::new(url) {
                    (api.webkit_web_view_load_uri)(webview, c_url.as_ptr());
                    (api.gtk_widget_show_all)(window);
                }
            }
        }

        emit("READY");

        std::thread::spawn(move || {
            let stdin = io::stdin();
            for line in stdin.lock().lines() {
                let Ok(line) = line else { break };
                if let Some(cmd) = parse_cmd(&line) {
                    let is_close = matches!(cmd, Cmd::Close);
                    let boxed = Box::into_raw(Box::new(cmd)).cast::<c_void>();
                    unsafe { (API.get().unwrap().g_idle_add)(handle_cmd_on_main, boxed) };
                    if is_close {
                        break;
                    }
                }
            }
            let boxed = Box::into_raw(Box::new(Cmd::Close)).cast::<c_void>();
            unsafe { (API.get().unwrap().g_idle_add)(handle_cmd_on_main, boxed) };
        });

        unsafe { (api.gtk_main)() };
    }
}

#[cfg(windows)]
mod windows_webview {
    use super::*;
    use std::io::BufRead;
    use tao::dpi::LogicalSize;
    use tao::event::{Event, WindowEvent};
    use tao::event_loop::{ControlFlow, EventLoopBuilder};
    use tao::window::WindowBuilder;
    use wry::{PageLoadEvent, WebViewBuilder};

    pub fn run(args: Args) {
        let event_loop = EventLoopBuilder::<Cmd>::with_user_event().build();
        let proxy = event_loop.create_proxy();

        let window = match WindowBuilder::new()
            .with_title(&args.title)
            .with_inner_size(LogicalSize::new(args.width as f64, args.height as f64))
            .with_visible(args.initial_url.is_some())
            .build(&event_loop)
        {
            Ok(w) => w,
            Err(e) => {
                eprintln!("aurora-html-helper: window build failed: {e}");
                emit("CLOSED");
                return;
            }
        };

        let mut builder = WebViewBuilder::new()
            .with_navigation_handler(|url| {
                let clean = url.replace(['\r', '\n'], "");
                emit(&format!("START 0 {clean}"));
                emit(&format!("URL 0 {clean}"));
                true
            })
            .with_on_page_load_handler(|event, url| {
                if matches!(event, PageLoadEvent::Finished) {
                    let clean = url.replace(['\r', '\n'], "");
                    emit(&format!("FINISHED {clean}"));
                }
            });

        if let Some(url) = &args.initial_url {
            builder = builder.with_url(url);
        }

        let webview = match builder.build(&window) {
            Ok(w) => w,
            Err(e) => {
                eprintln!("aurora-html-helper: WebView2 build failed: {e}");
                emit("CLOSED");
                return;
            }
        };

        emit("READY");

        std::thread::spawn(move || {
            let stdin = io::stdin();
            for line in stdin.lock().lines() {
                let Ok(line) = line else { break };
                if let Some(cmd) = parse_cmd(&line) {
                    let is_close = matches!(cmd, Cmd::Close);
                    if proxy.send_event(cmd).is_err() || is_close {
                        break;
                    }
                }
            }
            let _ = proxy.send_event(Cmd::Close);
        });

        event_loop.run(move |event, _, control_flow| {
            *control_flow = ControlFlow::Wait;
            match event {
                Event::UserEvent(Cmd::Load(url)) => {
                    let _ = webview.load_url(&url);
                    window.set_visible(true);
                }
                Event::UserEvent(Cmd::Size(w, h)) => {
                    window.set_inner_size(LogicalSize::new(w as f64, h as f64));
                }
                Event::UserEvent(Cmd::Close) => {
                    emit("CLOSED");
                    *control_flow = ControlFlow::Exit;
                }
                Event::WindowEvent { event: WindowEvent::CloseRequested, .. } => {
                    emit("CLOSED");
                    *control_flow = ControlFlow::Exit;
                }
                _ => {}
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_protocol_commands() {
        assert!(matches!(parse_cmd("LOAD https://example.com\n"), Some(Cmd::Load(u)) if u == "https://example.com"));
        assert!(matches!(parse_cmd("SIZE 800 600\r\n"), Some(Cmd::Size(800, 600))));
        assert!(matches!(parse_cmd("CLOSE"), Some(Cmd::Close)));
        assert!(parse_cmd("LOAD   ").is_none());
        assert!(parse_cmd("SIZE 0 100").is_none());
    }
}
