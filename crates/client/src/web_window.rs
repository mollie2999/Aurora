//! Steam's own web pages in a window of Aurora, drawn by `aurora-html-helper`
//! with the WebKitGTK of the system.
//!
//! The helper gets the web session through its standard input, a pipe that
//! only this process writes to. The cookies are not in its arguments or its
//! environment, and neither side logs them or writes them to disk.

use crate::market::{STEAM_WEB_HOSTS, Web};
use crate::{Event, Sink};
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::process::{ChildStdin, Command, Stdio};
use std::sync::{Arc, Mutex};

/// Shown in the window without the session: it only passes sign-ins on.
pub(crate) const SIGN_IN: &str = "login.steampowered.com";
pub(crate) const CHECKOUT: &str = "checkout.steampowered.com";
/// The hosts whose pages open in the window and are signed in there.
const HOSTS: [&str; 4] = [STEAM_WEB_HOSTS[0], STEAM_WEB_HOSTS[1], STEAM_WEB_HOSTS[2], CHECKOUT];
/// Where a payment begins. From these pages the window follows to PayPal, a
/// bank or whatever else a payment needs. The rule is `Payment` in the helper.
const PAYING: [&str; 4] = ["store.steampowered.com/cart", "store.steampowered.com/checkout", "store.steampowered.com/steamaccount/addfunds", CHECKOUT];

/// A page of Steam's website to show in Aurora's own window.
#[derive(Clone, Debug)]
pub struct WebPage {
    pub url: String,
    /// The language of the page: Steam's name for it, and its short code.
    pub language: &'static str,
    pub code: &'static str,
    /// What the window says, with a tab between the words: back, forward,
    /// reload, copied, not secure, minimize, maximize, close, why a page with a
    /// wrong certificate is not shown, that a page crashed, what to do then,
    /// what stands before the host of a site that isn't Steam's, and that a
    /// payment does not go to `{site}`.
    pub words: String,
}

/// Whether this is a page for the window, once its scheme is `https`.
pub fn is_steam_page(url: &reqwest::Url) -> bool {
    HOSTS.contains(&url.host_str().unwrap_or_default()) && matches!(url.scheme(), "https" | "http") && url.port().is_none() && url.username().is_empty() && url.password().is_none()
}

/// Whether a payment begins on this page or below it.
pub fn is_payment(url: &reqwest::Url) -> bool {
    let page = format!("{}{}", url.host_str().unwrap_or_default(), url.path());
    PAYING.iter().any(|first| page.strip_prefix(first).is_some_and(|more| more.is_empty() || more.starts_with('/')))
}

struct Helper {
    pid: u32,
    input: ChildStdin,
    /// The pages it got and has not shown yet.
    waiting: Arc<Mutex<Vec<String>>>,
}

/// The window while it is open. It closes when the last copy of this is
/// dropped: at a sign-out and when Aurora ends. Only a payment that is under way
/// goes on, with the session it has, until its window closes or is back in the shop.
#[derive(Clone, Default)]
pub struct Window(Arc<Mutex<Option<Helper>>>);

impl Window {
    /// Show `page`, in the window that is open if there is one. A helper that
    /// starts and cannot show the page says so later, with [`Event::WebPageFailed`].
    /// `closed`: what the limits of the account close, see [`Parental::closed`].
    /// It has to be the same for as long as the window is open.
    ///
    /// [`Parental::closed`]: model::parental::Parental::closed
    pub fn open(&self, web: &Web, closed: u32, page: &WebPage, sink: &Sink) -> Result<(), String> {
        if !cfg!(target_os = "linux") {
            return Err("only on Linux".into());
        }
        self.open_with(&helper_bin().ok_or("aurora-html-helper is missing")?, web, closed, page, sink)
    }

    fn open_with(&self, helper: &Path, web: &Web, closed: u32, page: &WebPage, sink: &Sink) -> Result<(), String> {
        let mut slot = self.0.lock().unwrap();
        let load = load(page, &HOSTS);
        if let Some(open) = slot.as_mut() {
            // A fresh token, but the first `sessionid`: pages that are still
            // open send it along with their forms.
            let mut waiting = open.waiting.lock().unwrap();
            if open.input.write_all((cookies(web, &HOSTS, false) + &load).as_bytes()).is_ok() {
                waiting.push(page.url.clone());
                return Ok(());
            }
        }
        let paying: String = PAYING.iter().map(|page| format!("PAYING {page}\n")).collect();
        let first = hosts(&HOSTS, closed, web.me) + &paying + &cookies(web, &HOSTS, true) + &load;

        let mut child = Command::new(helper)
            .arg("--pages")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| e.to_string())?;
        let (pid, input, output) = (child.id(), child.stdin.take().expect("piped"), child.stdout.take().expect("piped"));
        let waiting = Arc::new(Mutex::new(vec![page.url.clone()]));
        let mut helper = Helper { pid, input, waiting: waiting.clone() };
        let (window, sink) = (Arc::downgrade(&self.0), sink.clone());
        std::thread::spawn(move || {
            let mut used = false;
            for line in std::io::BufReader::new(output).lines().map_while(Result::ok) {
                let (verb, about) = line.split_once(' ').unwrap_or((&line, ""));
                match verb {
                    "SHOWN" | "FAILED" => {
                        used |= verb == "SHOWN";
                        // A page takes the place of those asked for before it.
                        let mut waiting = waiting.lock().unwrap();
                        if let Some(last) = waiting.iter().rposition(|url| url == about) {
                            waiting.drain(..=last);
                        }
                        if verb == "FAILED" {
                            sink(Event::WebPageFailed(about.into()));
                        }
                    }
                    "FRONT" => sink(Event::WebWindowToFront { pid, title: about.into() }),
                    "LINK" => sink(Event::WebLink(about.into())),
                    "PAYMENT" => sink(Event::MaybePaid),
                    _ => {}
                }
            }
            if let Some(window) = window.upgrade() {
                let mut slot = window.lock().unwrap();
                if slot.as_ref().is_some_and(|open| open.pid == pid) {
                    *slot = None;
                }
                waiting.lock().unwrap().drain(..).for_each(|url| sink(Event::WebPageFailed(url)));
                if used {
                    sink(Event::WebWindowClosed);
                }
            }
            let _ = child.wait();
        });
        // When it has already ended, the thread above says so.
        let _ = helper.input.write_all(first.as_bytes());
        *slot = Some(helper);
        Ok(())
    }
}

/// The lines that say which pages a helper may show.
pub(crate) fn hosts(names: &[&str], closed: u32, me: model::SteamId) -> String {
    names.iter().chain([&SIGN_IN]).map(|host| format!("HOST {host}\n")).collect::<String>() + &format!("LIMITS {closed} {me}\n")
}

/// The lines that show a page.
pub(crate) fn load(page: &WebPage, hosts: &[&str]) -> String {
    let language: String = hosts.iter().map(|host| format!("COOKIE {host} Steam_Language {}\n", page.language)).collect();
    format!("{language}LANGUAGES {} en\nWORDS {}\nLOAD {}\n", page.code, page.words, page.url)
}

/// The lines that hand over the session. None for a signed-out one.
pub(crate) fn cookies(web: &Web, hosts: &[&str], first: bool) -> String {
    let mut lines = String::new();
    for host in hosts.iter().filter(|_| !web.login.is_empty()) {
        lines += &format!("COOKIE {host} steamLoginSecure {}\n", web.login);
        if first {
            lines += &format!("COOKIE {host} sessionid {}\n", web.session_id);
        }
        if !web.parental.is_empty() {
            lines += &format!("COOKIE {host} steamparental {}\n", web.parental);
        }
    }
    lines
}

/// The helper is shipped beside the app. In dev both are in target/<profile>/.
pub(crate) fn helper_bin() -> Option<PathBuf> {
    #[cfg(test)]
    if let Some(stand_in) = STAND_IN.with_borrow(Clone::clone) {
        return Some(stand_in);
    }
    let named = std::env::var_os("AURORA_HTML_HELPER").map(PathBuf::from);
    let beside = || Some(std::env::current_exe().ok()?.parent()?.join("aurora-html-helper"));
    named.filter(|p| p.is_file()).or_else(|| beside().filter(|p| p.is_file()))
}

#[cfg(test)]
thread_local!(pub(crate) static STAND_IN: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) });

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn only_the_pages_of_steam_open_in_the_window() {
        let shown = |url: &str| is_steam_page(&url.parse().unwrap());
        for page in ["https://steamcommunity.com/market/", "http://steamcommunity.com/app/440", "https://help.steampowered.com/", "https://store.steampowered.com:443/account", "http://store.steampowered.com/cart/?snr=1", "https://store.steampowered.com/steamaccount/addfunds", "https://checkout.steampowered.com/checkout/"] {
            assert!(shown(page), "{page}");
        }
        for other in [
            "https://steamcommunity.com.evil.example/",
            "https://www.steamcommunity.com/",
            "https://steamcommunity.com:8443/",
            "https://steamcommunity.com@evil.example/",
            "https://me@steamcommunity.com/",
            "https://example.com/?https://steamcommunity.com/",
            "ftp://steamcommunity.com/",
            "https://checkout.steampowered.com.example/checkout/",
            "https://login.steampowered.com/",
        ] {
            assert!(!shown(other), "{other}");
        }
    }

    #[test]
    fn a_payment_begins_where_the_helper_says() {
        let pays = |url: &str| is_payment(&url.parse().unwrap());
        for page in ["https://store.steampowered.com/cart", "https://store.steampowered.com/cart/?snr=1", "https://store.steampowered.com/checkout/", "https://store.steampowered.com/steamaccount/addfunds#x", "https://checkout.steampowered.com/checkout/?purchasetype=self"] {
            assert!(pays(page), "{page}");
        }
        for page in ["https://store.steampowered.com/", "https://store.steampowered.com/carts", "https://store.steampowered.com/account/", "https://steamcommunity.com/cart", "https://store.steampowered.com/app/620/cart"] {
            assert!(!pays(page), "{page}");
        }
    }

    /// A stand-in for the helper that writes down what it gets.
    #[cfg(unix)]
    pub(crate) fn stand_in(dir: &Path, says: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let file = dir.join("helper");
        std::fs::write(&file, format!("#!/bin/sh\ncd \"$(dirname \"$0\")\"\necho \"$@\" > args\nenv > env\n{says}\n")).unwrap();
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o700)).unwrap();
        file
    }

    #[cfg(unix)]
    pub(crate) fn page(url: &str) -> WebPage {
        WebPage { url: url.into(), language: "french", code: "fr", words: "Précédent\tSuivant".into() }
    }

    #[cfg(unix)]
    pub(crate) fn sink() -> (Sink, std::sync::mpsc::Receiver<Event>) {
        let (tx, rx) = std::sync::mpsc::channel();
        (Arc::new(move |e| _ = tx.send(e)), rx)
    }

    #[cfg(unix)]
    pub(crate) const WAIT: std::time::Duration = std::time::Duration::from_secs(20);

    #[cfg(unix)]
    #[test]
    fn the_session_goes_through_the_pipe_and_nowhere_else() {
        let dir = tempfile::tempdir().unwrap();
        let helper = stand_in(dir.path(), "echo 'LINK https://example.com/a b'\necho PAYMENT\ncat > input\necho CLOSED\ntouch ended");
        let (sink, rx) = sink();
        let web = Web { login: "765%7C%7Csecret-token".into(), session_id: "secret-session".into(), ..Web::anonymous() };

        let window = Window::default();
        window.open_with(&helper, &web, 6, &page("https://steamcommunity.com/market/"), &sink).unwrap();
        assert!(matches!(rx.recv_timeout(WAIT), Ok(Event::WebLink(url)) if url == "https://example.com/a b"));
        assert!(matches!(rx.recv_timeout(WAIT), Ok(Event::MaybePaid)));
        // The second page goes to the same helper.
        let second = WebPage { language: "german", code: "de", words: "Zurück\tVor".into(), ..page("https://help.steampowered.com/") };
        window.open_with(Path::new("/nonexistent"), &web, 6, &second, &sink).unwrap();
        drop(window);
        let ended = std::time::Instant::now() + WAIT;
        while !dir.path().join("ended").exists() {
            assert!(std::time::Instant::now() < ended, "the helper goes on after the window is dropped");
            std::thread::sleep(std::time::Duration::from_millis(10));
        }

        let read = |name: &str| std::fs::read_to_string(dir.path().join(name)).unwrap();
        assert_eq!(read("args"), "--pages\n");
        assert!(!read("env").contains("secret"));
        let input = read("input");
        for host in HOSTS {
            assert_eq!(input.matches(&format!("COOKIE {host} steamLoginSecure 765%7C%7Csecret-token\n")).count(), 2, "{host}");
            assert_eq!(input.matches(&format!("COOKIE {host} sessionid secret-session\n")).count(), 1, "{host}");
        }
        assert!(input.contains("HOST login.steampowered.com\nLIMITS 6 0\n") && !input.contains("COOKIE login"));
        assert!(input.contains("PAYING store.steampowered.com/cart\n") && input.contains("PAYING checkout.steampowered.com\n"));
        assert!(input.contains("LANGUAGES fr en\nWORDS Précédent\tSuivant\nLOAD https://steamcommunity.com/market/\n"));
        assert!(input.contains("COOKIE steamcommunity.com Steam_Language german\n"));
        assert!(input.ends_with("LANGUAGES de en\nWORDS Zurück\tVor\nLOAD https://help.steampowered.com/\n"));
        assert!(rx.try_recv().is_err(), "nothing has failed when Aurora closes the window itself");
    }

    /// The helper is told about three pages and says `says` before it dies. The pages
    /// that failed, and "closed" when the window had shown one.
    #[cfg(unix)]
    fn failed_of_three(says: &str) -> Vec<String> {
        let dir = tempfile::tempdir().unwrap();
        let helper = stand_in(dir.path(), &format!("while read -r line; do case $line in *com/3) break;; esac; done\n{says}"));
        let (sink, rx) = sink();
        let window = Window::default();
        for n in 1..=3 {
            window.open_with(&helper, &Web::anonymous(), 0, &page(&format!("https://steamcommunity.com/{n}")), &sink).unwrap();
        }
        let mut failed = Vec::new();
        // The last sender goes with the thread that reads what the helper says.
        drop(sink);
        while let Ok(event) = rx.recv_timeout(WAIT) {
            failed.push(match event {
                Event::WebPageFailed(url) => url.trim_start_matches("https://steamcommunity.com/").to_string(),
                Event::WebWindowClosed => "closed".into(),
                event => panic!("{event:?}"),
            });
        }
        failed
    }

    #[cfg(unix)]
    #[test]
    fn pages_that_were_not_shown_come_back() {
        assert!(Window::default().open_with(Path::new("/nonexistent"), &Web::anonymous(), 0, &page("https://steamcommunity.com/"), &sink().0).is_err());
        assert_eq!(failed_of_three("echo CLOSED"), ["1", "2", "3"], "WebKit is missing");
        assert_eq!(failed_of_three("kill -ABRT $$"), ["1", "2", "3"], "WebKit cannot start its processes");
        assert_eq!(failed_of_three("echo 'SHOWN https://steamcommunity.com/2'\nkill -ABRT $$"), ["3", "closed"], "the second took the place of the first");
        assert_eq!(failed_of_three("echo 'SHOWN https://steamcommunity.com/3'\nkill -ABRT $$"), ["closed"]);
        assert_eq!(failed_of_three("echo 'FAILED https://steamcommunity.com/3'\necho CLOSED"), ["3"]);
    }
}
