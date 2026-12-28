//! Steam's own web pages inside Aurora's window. `aurora-html-helper` draws
//! them without a window (`hidden.rs` there has the lines both sides say), and
//! the interface shows the pixels and passes on what the player does.
//!
//! It is a second helper beside the one of [`crate::web_window`], with a private
//! session of its own. The page of a payment never shows here: the helper ends
//! some minutes after Aurora's page was left, and a payment must not end halfway.
//! It goes to the window.

// Elsewhere than on Linux `View::new` says no, and nothing here is used.
#![cfg_attr(not(target_os = "linux"), allow(dead_code, unused_imports))]

use crate::market::{STEAM_WEB_HOSTS, Web};
use crate::web_window::{CHECKOUT, WebPage, cookies, hosts, load};
use crate::{Event, Sink};
use std::collections::BTreeMap;
use std::fmt::{self, Display};
use std::fs::File;
use std::io::{BufRead, Write};
use std::process::ChildStdin;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex, MutexGuard};

/// The part of a page that has changed, in pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    /// Width and height of the whole page.
    pub page: [usize; 2],
    pub at: [usize; 2],
    pub size: [usize; 2],
}

/// A drop-down list, with its field on the page as left, top, width and height.
#[derive(Clone, Debug, PartialEq)]
pub struct List {
    pub field: [i32; 4],
    pub entries: Vec<Entry>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub text: String,
    pub chosen: bool,
    pub enabled: bool,
    /// One of a group.
    pub inside: bool,
    /// The name of a group.
    pub group: bool,
}

/// What was clicked with the right button.
#[derive(Clone, Debug, PartialEq)]
pub struct Menu {
    pub at: [f32; 2],
    pub selection: bool,
    pub field: bool,
    pub link: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Asks {
    /// Tells something and waits.
    Nothing,
    YesOrNo,
    Text,
    /// Whether to leave the page.
    Leave,
}

/// The page waits for the answer.
#[derive(Clone, Debug, PartialEq)]
pub struct Question {
    pub asks: Asks,
    pub text: String,
    /// The text that is there already.
    pub there: String,
}

#[derive(Clone, Debug, PartialEq)]
pub enum End {
    /// The page has closed itself, or has given its address away before it
    /// showed anything. Also after a sign-out.
    Closed,
    /// It cannot be shown here, and why.
    Failed(String),
    /// No page can be seen here on this computer.
    Unseen(String),
    /// It needs another [`View`]: it crashed while it filled the whole screen, or
    /// other limits apply to the account now.
    Again,
}

/// What is known about the page.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Seen {
    pub url: String,
    pub title: String,
    pub loading: bool,
    /// Whether the arrows lead somewhere.
    pub back: bool,
    pub forward: bool,
    /// With a valid certificate.
    pub secure: bool,
    /// The name of the cursor in CSS.
    pub cursor: String,
    pub hint: String,
    /// The caret, while the keyboard is in a field.
    pub caret: Option<[i32; 4]>,
    /// That field is for a password.
    pub secret: bool,
    pub list: Option<List>,
    pub menu: Option<Menu>,
    pub question: Option<Question>,
    /// Something on the page wants the whole screen, and fills the page.
    pub full: bool,
    /// The address where no server answered, until something else loads.
    pub lost: Option<String>,
    /// How often [`Input::Find`] was found, at most [`FOUND`] times.
    pub found: usize,
    /// Pages that came after one another in the history, by a click or a script:
    /// the address that was left and the new one. Not what the app has asked for.
    pub steps: Vec<[String; 2]>,
    /// Where a server has led the page instead of the address that was asked for: that
    /// one, and the new one. Told right after the new address.
    pub led: Vec<[String; 2]>,
    /// How many times something has finished loading, or could not.
    pub loads: u32,
    /// For the clipboard.
    pub copied: Option<String>,
    pub end: Option<End>,
    frame: Option<Frame>,
}

/// There may be more places of a text than this.
pub const FOUND: usize = 1000;

/// What the player does. Places are pixels of the page. `held` has the keys and
/// buttons that are down, in the bits of GDK, which also numbers the keys.
#[derive(Clone, Copy, Debug)]
pub enum Input<'a> {
    Size { width: usize, height: usize, zoom: f32 },
    Move { at: [f32; 2], held: u32 },
    Out,
    Button { down: bool, button: u8, at: [f32; 2], held: u32 },
    /// In notches, to the right and down.
    Wheel { at: [f32; 2], by: [f32; 2], held: u32 },
    Key { down: bool, key: u32, held: u32 },
    Text(&'a str),
    /// What an input method shows so far, and the cursor in it.
    Preedit(usize, &'a str),
    Commit(&'a str),
    Focus(bool),
    Copy,
    Cut,
    Paste(&'a str),
    /// To this page of the history, which is before the present one or after it.
    Go { back: bool, url: &'a str },
    Reload,
    /// Mark a text on the page and go to the first one. Nothing: it is over.
    Find(&'a str),
    FindNext,
    FindPrevious,
    /// An entry of the list, by its place.
    Pick(Option<usize>),
    Answer(bool, &'a str),
    /// Whether the page is on screen. It pauses while it is not. After ten minutes
    /// of that the helper ends, or sooner when memory gets short.
    Show(bool),
}

impl Display for Input<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            Input::Size { width, height, zoom } => write!(f, "SIZE {width} {height} {zoom}"),
            Input::Move { at: [x, y], held } => write!(f, "MOVE {x} {y} {held}"),
            Input::Out => f.write_str("OUT"),
            Input::Button { down, button, at: [x, y], held } => write!(f, "{} {button} {x} {y} {held}", if down { "PRESS" } else { "RELEASE" }),
            Input::Wheel { at: [x, y], by: [right, down], held } => write!(f, "WHEEL {x} {y} {right} {down} {held}"),
            Input::Key { down, key, held } => write!(f, "KEY {} {key} {held}", u8::from(down)),
            Input::Text(text) => write!(f, "TEXT {}", escaped(text)),
            Input::Preedit(cursor, text) => write!(f, "PREEDIT {cursor} {}", escaped(text)),
            Input::Commit(text) => write!(f, "COMMIT {}", escaped(text)),
            Input::Focus(on) => write!(f, "FOCUS {}", u8::from(on)),
            Input::Copy => f.write_str("COPY"),
            Input::Cut => f.write_str("CUT"),
            Input::Paste(text) => write!(f, "PASTE {}", escaped(text)),
            Input::Go { back, url } => write!(f, "GO {} {url}", if back { -1 } else { 1 }),
            Input::Reload => f.write_str("RELOAD"),
            Input::Find(text) => write!(f, "FIND {}", escaped(text)),
            Input::FindNext => f.write_str("SEEK 1"),
            Input::FindPrevious => f.write_str("SEEK -1"),
            Input::Pick(Some(entry)) => write!(f, "PICK {entry}"),
            Input::Pick(None) => f.write_str("PICK -1"),
            Input::Answer(yes, text) => write!(f, "ANSWER {} {}", u8::from(yes), escaped(text)),
            Input::Show(on) => write!(f, "SHOW {}", u8::from(on)),
        }
    }
}

/// A text on one line. [`plain`] turns it back.
fn escaped(text: &str) -> String {
    text.replace('\\', "\\\\").replace('\n', "\\n").replace('\t', "\\t").replace(['\r', '\0'], "")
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

fn numbers<T: std::str::FromStr, const N: usize>(words: &str) -> Option<[T; N]> {
    words.split(' ').map(|word| word.parse().ok()).collect::<Option<Vec<T>>>()?.try_into().ok()
}

impl Seen {
    /// A line of the helper about the page. False for any other line.
    fn hear(&mut self, line: &str) -> bool {
        let (verb, about) = line.split_once(' ').unwrap_or((line, ""));
        let (first, rest) = about.split_once('\t').unwrap_or((about, ""));
        match verb {
            "FRAME" => {
                if let Some([width, height, x, y, w, h]) = numbers::<usize, 6>(about)
                    && w > 0 && h > 0 && x + w <= width && y + h <= height && width.max(height) <= 8192
                {
                    self.frame = Some(Frame { page: [width, height], at: [x, y], size: [w, h] });
                }
            }
            "AT" => {
                let (mut words, before) = (about.splitn(5, ' '), self.loading);
                [self.loading, self.back, self.forward, self.secure] = [(); 4].map(|()| words.next() == Some("1"));
                self.url = words.next().unwrap_or_default().into();
                if self.loading {
                    self.lost = None;
                }
                self.loads += u32::from(before && !self.loading);
            }
            "STEP" => self.steps.push([first.into(), rest.into()]),
            "LED" => self.led.push([first.into(), rest.into()]),
            "TITLE" => self.title = plain(about),
            "CURSOR" => self.cursor = about.into(),
            "HINT" => self.hint = plain(about),
            "CARET" => {
                let place = numbers::<i32, 5>(about);
                self.caret = place.map(|[x, y, width, height, _]| [x, y, width, height]);
                self.secret = place.is_some_and(|place| place[4] == 1);
            }
            "LIST" => {
                let entry = |entry: &str| {
                    let (kind, text) = entry.split_once(' ')?;
                    let kind: u8 = kind.parse().ok()?;
                    Some(Entry { text: plain(text), chosen: kind & 1 != 0, enabled: kind & 2 != 0, inside: kind & 4 != 0, group: kind & 8 != 0 })
                };
                self.list = numbers(first).map(|field| List { field, entries: rest.split('\t').filter_map(entry).collect() });
            }
            "MENU" => {
                self.menu = numbers::<f32, 3>(first).map(|[x, y, kind]| {
                    let kind = kind as u8;
                    Menu { at: [x, y], selection: kind & 1 != 0, field: kind & 2 != 0, link: Some(rest.to_string()).filter(|link| !link.is_empty()) }
                });
            }
            "ASK" => {
                let asks = [Asks::Nothing, Asks::YesOrNo, Asks::Text, Asks::Leave].get(first.parse().unwrap_or(0_usize)).copied().unwrap_or(Asks::Nothing);
                let (text, there) = rest.split_once('\t').unwrap_or((rest, ""));
                self.question = Some(Question { asks, text: plain(text), there: plain(there) });
            }
            "COPIED" => self.copied = Some(plain(about)),
            "FULL" => self.full = about == "1",
            "LOST" => self.lost = Some(about.into()),
            "FOUND" => self.found = about.parse().unwrap_or(0),
            "GONE" => self.end = self.end.take().or(Some(End::Closed)),
            "UNSEEN" => self.end = Some(End::Unseen(about.into())),
            "AGAIN" => self.end = Some(End::Again),
            "FAILED" => self.end = Some(End::Failed("the page cannot be shown".into())),
            _ => return false,
        }
        true
    }
}

#[derive(Default)]
struct Pipe {
    input: Option<ChildStdin>,
    /// What was said before the helper has started.
    waiting: String,
    /// The interface has left the page, or the session is over.
    left: bool,
}

struct Shared {
    pipe: Mutex<Pipe>,
    seen: Mutex<Seen>,
    /// Memory for one [`Frame`], RGBA without gaps.
    pixels: File,
    wake: Box<dyn Fn() + Send + Sync>,
}

impl Shared {
    fn end(&self, end: End) {
        let mut seen = self.seen.lock().unwrap();
        seen.end.get_or_insert(end);
        drop(seen);
        (self.wake)();
    }
}

/// A page in the hands of the interface. Dropping it leaves the page: the helper
/// ends, or stays for the windows that the page has opened.
pub struct View(Arc<Shared>);

impl View {
    /// `wake` is called from another thread when there is something new.
    pub fn new(wake: impl Fn() + Send + Sync + 'static) -> std::io::Result<Self> {
        Ok(Self(Arc::new(Shared { pipe: Mutex::default(), seen: Mutex::default(), pixels: memory()?, wake: Box::new(wake) })))
    }

    /// For [`crate::Command::OpenWebView`].
    pub fn door(&self) -> Door {
        Door(self.0.clone())
    }

    pub fn seen(&self) -> MutexGuard<'_, Seen> {
        self.0.seen.lock().unwrap()
    }

    pub fn say(&self, what: Input) {
        let mut pipe = self.0.pipe.lock().unwrap();
        let line = format!("{what}\n");
        match &mut pipe.input {
            Some(input) => _ = input.write_all(line.as_bytes()),
            None => pipe.waiting += &line,
        }
    }

    /// What was said until now, while there is no helper that hears it.
    pub fn waiting(&self) -> String {
        self.0.pipe.lock().unwrap().waiting.clone()
    }

    /// The pixels that are new, RGBA. After that the helper sends the next ones.
    pub fn frame(&self) -> Option<(Frame, Vec<u8>)> {
        let frame = self.seen().frame.take()?;
        let mut pixels = vec![0; frame.size[0] * frame.size[1] * 4];
        #[cfg(unix)]
        let read = std::os::unix::fs::FileExt::read_exact_at(&self.0.pixels, &mut pixels, 0);
        #[cfg(not(unix))]
        let read = std::io::Read::read_exact(&mut &self.0.pixels, &mut pixels);
        if let Some(input) = &mut self.0.pipe.lock().unwrap().input {
            let _ = input.write_all(b"TAKEN\n");
        }
        read.is_ok().then_some((frame, pixels))
    }
}

impl Drop for View {
    fn drop(&mut self) {
        let mut pipe = self.0.pipe.lock().unwrap();
        pipe.left = true;
        if let Some(input) = &mut pipe.input {
            let _ = input.write_all(b"LEAVE\n");
        }
    }
}

#[cfg(target_os = "linux")]
fn memory() -> std::io::Result<File> {
    Ok(rustix::fs::memfd_create("aurora-page", rustix::fs::MemfdFlags::CLOEXEC)?.into())
}

#[cfg(not(target_os = "linux"))]
fn memory() -> std::io::Result<File> {
    Err(std::io::ErrorKind::Unsupported.into())
}

/// The side of a [`View`] that the session gets.
#[derive(Clone)]
pub struct Door(Arc<Shared>);

impl Door {
    /// The page cannot be shown here.
    pub fn fail(&self, why: String) {
        self.0.end(End::Failed(why));
    }
}

/// The hosts whose pages show here: those of the window without the checkout.
const HOSTS: [&str; 3] = STEAM_WEB_HOSTS;

/// The helpers of a session. They end when the last copy of this is dropped: at
/// a sign-out and when Aurora ends.
#[derive(Clone, Default)]
pub struct Views(Arc<Session>);

#[derive(Default)]
struct Session {
    open: Mutex<Vec<Kept>>,
    /// What a helper leaves for the next one: host, name and value of the cookies
    /// with the answer to the question about cookies, and with the age.
    cookies: Mutex<BTreeMap<[String; 2], String>>,
    /// See [`Views::renew`].
    over: AtomicBool,
}

struct Kept(Arc<Shared>);

impl Drop for Kept {
    fn drop(&mut self) {
        let mut pipe = self.0.pipe.lock().unwrap();
        pipe.left = true;
        pipe.input = None;
        drop(pipe);
        self.0.end(End::Closed);
    }
}

impl Views {
    /// The limits of the account have changed, and with them what the cookies open.
    /// The helpers end, and the pages ask for others.
    pub fn renew(&mut self) {
        let old = std::mem::take(self);
        // A page may still wait for the sign-in with a copy of this.
        old.0.over.store(true, Relaxed);
        old.0.open.lock().unwrap().drain(..).for_each(|kept| kept.0.end(End::Again));
    }

    /// Show `page` in the view behind `door`. It says itself when that fails later on.
    /// `closed`: as for the window.
    pub fn open(&self, web: &Web, closed: u32, door: &Door, page: &WebPage, sink: &Sink) {
        let Some(helper) = crate::web_window::helper_bin() else { return door.0.end(End::Unseen("aurora-html-helper is missing".into())) };
        if let Err(why) = self.open_with(&helper, web, closed, door, page, sink) {
            door.fail(why);
        }
    }

    #[cfg(not(target_os = "linux"))]
    fn open_with(&self, _: &std::path::Path, _: &Web, _: u32, _: &Door, _: &WebPage, _: &Sink) -> Result<(), String> {
        Err("only on Linux".into())
    }

    #[cfg(target_os = "linux")]
    fn open_with(&self, helper: &std::path::Path, web: &Web, closed: u32, door: &Door, page: &WebPage, sink: &Sink) -> Result<(), String> {
        use std::os::fd::AsRawFd;
        use std::os::unix::process::CommandExt;
        use std::process::{Command, Stdio};

        let shared = &door.0;
        if self.0.over.load(Relaxed) {
            shared.end(End::Again);
            return Ok(());
        }
        let mut pipe = shared.pipe.lock().unwrap();
        if pipe.left {
            return Ok(());
        }
        if let Some(input) = &mut pipe.input {
            // A fresh token, but the first `sessionid`: the page sends it along with its forms.
            return input.write_all((cookies(web, &HOSTS, false) + &load(page, &HOSTS)).as_bytes()).map_err(|e| e.to_string());
        }
        let before: String = self.0.cookies.lock().unwrap().iter().map(|([host, name], value)| format!("COOKIE {host} {name} {value}\n")).collect();
        let first = hosts(&HOSTS, closed, web.me) + &pipe.waiting + &before + &cookies(web, &HOSTS, true) + &load(page, &HOSTS);

        let pixels = shared.pixels.as_raw_fd();
        let mut command = Command::new(helper);
        command.args(["--pages", "--hidden", &pixels.to_string()]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
        // Only this process gets the file. It is open as long as `shared` is.
        unsafe {
            command.pre_exec(move || if libc::fcntl(pixels, libc::F_SETFD, 0) == 0 { Ok(()) } else { Err(std::io::Error::last_os_error()) });
        }
        let mut child = command.spawn().map_err(|e| e.to_string())?;
        let (mut input, output) = (child.stdin.take().expect("piped"), child.stdout.take().expect("piped"));
        // When it has already ended, the thread below says so.
        let _ = input.write_all(first.as_bytes());
        pipe.input = Some(input);
        drop(pipe);

        self.0.open.lock().unwrap().push(Kept(shared.clone()));
        let (shared, sink, session) = (shared.clone(), sink.clone(), Arc::downgrade(&self.0));
        std::thread::spawn(move || {
            let mut heard = false;
            for line in std::io::BufReader::new(output).lines().map_while(Result::ok) {
                match line.split_once(' ') {
                    Some(("LINK", url)) if url.strip_prefix("https://").is_some_and(|rest| rest.split(['/', '?', '#']).next() == Some(CHECKOUT)) => sink(Event::WebBeside(url.into())),
                    Some(("LINK", url)) => sink(Event::WebLink(url.into())),
                    Some(("TAB", url)) => sink(Event::WebBeside(url.into())),
                    Some(("KEPT", cookie)) => {
                        if let (Some(session), [host, name, value]) = (session.upgrade(), &cookie.splitn(3, ' ').collect::<Vec<_>>()[..]) {
                            session.cookies.lock().unwrap().insert([host.to_string(), name.to_string()], value.to_string());
                        }
                    }
                    _ => {
                        if shared.seen.lock().unwrap().hear(&line) {
                            heard = true;
                            (shared.wake)();
                        }
                    }
                }
            }
            shared.pipe.lock().unwrap().input = None;
            // Without WebKitGTK it ends before it has said anything about a page.
            shared.end(if heard { End::Failed("the helper has ended".into()) } else { End::Unseen("the helper could not start".into()) });
            // The memory of the picture goes with the last one that has it.
            let ended = session.upgrade().and_then(|session| {
                let mut open = session.open.lock().unwrap();
                open.iter().position(|kept| Arc::ptr_eq(&kept.0, &shared)).map(|at| open.swap_remove(at))
            });
            drop(ended);
            let _ = child.wait();
        });
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_the_player_does_goes_on_one_line() {
        for (input, line) in [
            (Input::Size { width: 1266, height: 1240, zoom: 1.25 }, "SIZE 1266 1240 1.25"),
            (Input::Move { at: [10.5, 20.0], held: 256 }, "MOVE 10.5 20 256"),
            (Input::Out, "OUT"),
            (Input::Button { down: true, button: 1, at: [10.0, 20.0], held: 0 }, "PRESS 1 10 20 0"),
            (Input::Button { down: false, button: 3, at: [10.0, 20.0], held: 1024 }, "RELEASE 3 10 20 1024"),
            (Input::Wheel { at: [10.0, 20.0], by: [0.0, -1.5], held: 4 }, "WHEEL 10 20 0 -1.5 4"),
            (Input::Key { down: true, key: 65293, held: 0 }, "KEY 1 65293 0"),
            (Input::Text(" é"), "TEXT  é"),
            (Input::Preedit(1, "に ほ"), "PREEDIT 1 に ほ"),
            (Input::Preedit(0, ""), "PREEDIT 0 "),
            (Input::Commit("日本"), "COMMIT 日本"),
            (Input::Focus(false), "FOCUS 0"),
            (Input::Paste("one\r\ntwo\\n\0"), r"PASTE one\ntwo\\n"),
            (Input::Go { back: true, url: "https://steamcommunity.com/" }, "GO -1 https://steamcommunity.com/"),
            (Input::Show(false), "SHOW 0"),
            (Input::Find("two words"), "FIND two words"),
            (Input::Find(""), "FIND "),
            (Input::FindPrevious, "SEEK -1"),
            (Input::Pick(None), "PICK -1"),
            (Input::Pick(Some(4)), "PICK 4"),
            (Input::Answer(true, "a b"), "ANSWER 1 a b"),
        ] {
            assert_eq!(input.to_string(), line);
        }
    }

    #[test]
    fn reads_what_the_helper_says_about_the_page() {
        let mut seen = Seen::default();
        let mut hear = |line: &str| {
            assert!(seen.hear(line), "{line}");
            seen.clone()
        };
        let at = hear("AT 1 0 1 1 https://store.steampowered.com/app/620/?a=b c");
        assert!(at.loading && !at.back && at.forward && at.secure && at.url == "https://store.steampowered.com/app/620/?a=b c");
        assert_eq!(hear(r"TITLE a\tb").title, "a\tb");
        assert_eq!(hear("CURSOR ew-resize").cursor, "ew-resize");
        let caret = hear("CARET 10 -20 1 18 0");
        assert_eq!((caret.caret, caret.secret), (Some([10, -20, 1, 18]), false));
        assert!(hear("CARET 10 -20 1 18 1").secret);
        let none = hear("CARET");
        assert_eq!((none.caret, none.secret), (None, false));
        assert_eq!(hear("STEP https://store.steampowered.com/\thttps://store.steampowered.com/app/620/").steps, [["https://store.steampowered.com/".to_string(), "https://store.steampowered.com/app/620/".into()]]);
        assert_eq!(hear("LED https://steamcommunity.com/profiles/5/\thttps://steamcommunity.com/id/ada/").led, [["https://steamcommunity.com/profiles/5/".to_string(), "https://steamcommunity.com/id/ada/".into()]]);
        assert_eq!(hear("FRAME 1266 1240 27 213 808 455").frame, Some(Frame { page: [1266, 1240], at: [27, 213], size: [808, 455] }));
        for outside in ["FRAME 10 10 5 5 6 5", "FRAME 10 10 0 0 0 5", "FRAME 9000 10 0 0 1 1", "FRAME 10 10 0 0 10"] {
            let mut seen = Seen::default();
            assert!(seen.hear(outside) && seen.frame.is_none(), "{outside}");
        }
        let list = hear("LIST 20 240 200 40\t8 Group\t7 one\t4 two\\tthree").list.unwrap();
        let entry = |text: &str, chosen, enabled, inside, group| Entry { text: text.into(), chosen, enabled, inside, group };
        assert_eq!(list, List { field: [20, 240, 200, 40], entries: vec![entry("Group", false, false, false, true), entry("one", true, true, true, false), entry("two\tthree", false, false, true, false)] });
        assert_eq!(hear("LIST").list, None);
        assert_eq!(hear("MENU 40.5 430 0\thttps://example.com/").menu, Some(Menu { at: [40.5, 430.0], selection: false, field: false, link: Some("https://example.com/".into()) }));
        assert_eq!(hear("MENU 1 2 3\t").menu, Some(Menu { at: [1.0, 2.0], selection: true, field: true, link: None }));
        assert_eq!(hear("ASK 2\tYour\\nname?\tme").question, Some(Question { asks: Asks::Text, text: "Your\nname?".into(), there: "me".into() }));
        assert_eq!(hear("COPIED one\\ntwo").copied, Some("one\ntwo".into()));
        assert!(hear("FULL 1").full && !hear("FULL 0").full);
        assert_eq!(hear("FOUND 12").found, 12);
        assert_eq!(hear("LOST https://help.steampowered.com/").lost.as_deref(), Some("https://help.steampowered.com/"));
        assert!(hear("AT 0 0 0 0 https://store.steampowered.com/").lost.is_some() && hear("AT 1 0 0 0 https://store.steampowered.com/").lost.is_none());
        assert_eq!([hear("AT 1 0 0 0 x").loads, hear("AT 0 0 0 0 x").loads, hear("AT 0 0 0 0 x").loads], [1, 2, 2]);
        assert_eq!(hear("AGAIN").end, Some(End::Again));
        assert_eq!(hear("UNSEEN why not").end, Some(End::Unseen("why not".into())));
        assert_eq!(hear("GONE").end, Some(End::Unseen("why not".into())), "the first reason stays");
        assert!(!seen.hear("SHOWN https://store.steampowered.com/"));
    }

    #[cfg(target_os = "linux")]
    mod with_a_stand_in {
        use super::*;
        use crate::web_window::tests::{WAIT, page, sink, stand_in};
        use std::path::Path;
        use std::sync::mpsc::Receiver;

        fn until(what: &str, done: impl Fn() -> bool) {
            let end = std::time::Instant::now() + WAIT;
            while !done() {
                assert!(std::time::Instant::now() < end, "{what}");
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        }

        fn view() -> (View, Receiver<()>) {
            let (tx, rx) = std::sync::mpsc::channel();
            (View::new(move || _ = tx.send(())).unwrap(), rx)
        }

        #[test]
        fn a_page_is_drawn_into_the_memory_and_ends_with_the_view() {
            let dir = tempfile::tempdir().unwrap();
            // Two pixels, then what the interface says until it leaves.
            let says = "printf abcdefgh > /proc/self/fd/$3\necho 'FRAME 4 3 1 2 2 1'\necho 'LINK https://example.com/'\necho 'LINK https://checkout.steampowered.com/checkout/?a=1'\necho 'TAB https://store.steampowered.com/app/400/'\n\
                        while read -r line; do echo \"$line\" >> input; [ \"$line\" = LEAVE ] && break; done\necho 'KEPT store.steampowered.com birthtime 1 2'\necho GONE\necho CLOSED\ntouch ended";
            let helper = stand_in(dir.path(), says);
            let (sink, rx) = sink();
            let web = Web { login: "765%7C%7Csecret-token".into(), session_id: "secret-session".into(), ..Web::anonymous() };
            let (views, (view, woken)) = (Views::default(), view());
            view.say(Input::Size { width: 4, height: 3, zoom: 1.0 });
            views.open_with(&helper, &web, 0, &view.door(), &page("https://store.steampowered.com/app/620/"), &sink).unwrap();

            woken.recv_timeout(WAIT).unwrap();
            assert_eq!(view.frame(), Some((Frame { page: [4, 3], at: [1, 2], size: [2, 1] }, b"abcdefgh".to_vec())));
            assert_eq!(view.frame(), None);
            assert!(matches!(rx.recv_timeout(WAIT), Ok(Event::WebLink(url)) if url == "https://example.com/"));
            assert!(matches!(rx.recv_timeout(WAIT), Ok(Event::WebBeside(url)) if url == "https://checkout.steampowered.com/checkout/?a=1"));
            assert!(matches!(rx.recv_timeout(WAIT), Ok(Event::WebBeside(url)) if url == "https://store.steampowered.com/app/400/"));
            views.open_with(Path::new("/nonexistent"), &web, 0, &view.door(), &page("https://steamcommunity.com/market/"), &sink).unwrap();
            let door = view.door();
            drop(view);
            until("the helper goes on after the page was left", || dir.path().join("ended").exists());

            let read = |name: &str| std::fs::read_to_string(dir.path().join(name)).unwrap();
            assert!(read("args").starts_with("--pages --hidden "));
            assert!(!read("args").contains("secret") && !read("env").contains("secret"));
            let input = read("input");
            assert!(input.starts_with("HOST steamcommunity.com\nHOST store.steampowered.com\nHOST help.steampowered.com\nHOST login.steampowered.com\nLIMITS 0 0\nSIZE 4 3 1\n"), "{input}");
            assert!(!input.contains("checkout") && !input.contains("PAYING") && !input.contains("COOKIE login"), "a payment goes to the window");
            assert_eq!(input.matches("steamLoginSecure 765%7C%7Csecret-token\n").count(), 2 * HOSTS.len());
            assert_eq!(input.matches("sessionid secret-session\n").count(), HOSTS.len());
            assert!(input.contains("LOAD https://store.steampowered.com/app/620/\n") && input.contains("TAKEN\n"));
            assert!(input.ends_with("LOAD https://steamcommunity.com/market/\nLEAVE\n"));
            // Nothing holds the memory of its picture any more, and the next one gets the cookie.
            until("the picture stays in memory", || views.0.open.lock().unwrap().is_empty());
            let dir = tempfile::tempdir().unwrap();
            let next = View::new(|| ()).unwrap();
            views.open_with(&stand_in(dir.path(), "cat > input"), &web, 0, &next.door(), &page("https://store.steampowered.com/"), &sink).unwrap();
            until("the cookie is lost", || std::fs::read_to_string(dir.path().join("input")).is_ok_and(|input| input.contains("COOKIE store.steampowered.com birthtime 1 2\n")));
            // A page that was left before the session could open it starts nothing.
            views.open_with(Path::new("/nonexistent"), &web, 0, &door, &page("https://steamcommunity.com/"), &sink).unwrap();
        }

        #[test]
        fn other_limits_end_the_helper_and_the_page_asks_for_another() {
            let dir = tempfile::tempdir().unwrap();
            let (sink, _rx) = sink();
            let (mut views, (shown, _woken), (waits, _)) = (Views::default(), view(), view());
            let helper = stand_in(dir.path(), "cat > input\ntouch ended");
            let web = Web { me: 5, ..Web::anonymous() };
            views.open_with(&helper, &web, 34814, &shown.door(), &page("https://store.steampowered.com/news/"), &sink).unwrap();
            // This one still waits for the sign-in.
            let before = views.clone();
            views.renew();
            until("the helper goes on with the limits from before", || dir.path().join("ended").exists());
            assert!(std::fs::read_to_string(dir.path().join("input")).unwrap().contains("\nLIMITS 34814 5\n"));
            assert_eq!(shown.seen().end, Some(End::Again));
            before.open_with(Path::new("/nonexistent"), &web, 34814, &waits.door(), &page("https://store.steampowered.com/news/"), &sink).unwrap();
            assert_eq!(waits.seen().end, Some(End::Again));
        }

        #[test]
        fn a_sign_out_ends_the_helper_and_a_lost_helper_says_so() {
            let dir = tempfile::tempdir().unwrap();
            let (sink, _rx) = sink();
            let (views, (page_of_view, _woken)) = (Views::default(), view());
            let helper = stand_in(dir.path(), "cat > input\ntouch ended");
            views.open_with(&helper, &Web::anonymous(), 0, &page_of_view.door(), &page("https://steamcommunity.com/"), &sink).unwrap();
            drop(views);
            until("the helper goes on after the sign-out", || dir.path().join("ended").exists());
            assert_eq!(page_of_view.seen().end, Some(End::Closed));

            // One that never spoke of a page cannot do so on this computer.
            for (says, spoke) in [("echo 'AT 1 0 0 1 https://steamcommunity.com/'\nkill -ABRT $$", true), ("kill -ABRT $$", false)] {
                let dir = tempfile::tempdir().unwrap();
                let (views, (lost, _woken)) = (Views::default(), view());
                views.open_with(&stand_in(dir.path(), says), &Web::anonymous(), 0, &lost.door(), &page("https://steamcommunity.com/"), &sink).unwrap();
                until("nobody says that the helper is lost", || lost.seen().end.is_some());
                assert!(matches!((&lost.seen().end, spoke), (Some(End::Failed(_)), true) | (Some(End::Unseen(_)), false)), "{says}");
            }
        }
    }
}
