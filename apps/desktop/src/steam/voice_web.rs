//! How a voice chat begins. Aurora makes the calls itself as soon as it can.
//! Until then the same buttons open Steam's own web chat in a browser that is
//! installed: its page takes calls in Chrome, Chromium and Edge only.

use crate::builtin::community::Sender;
use client::{Command, State as Client};
use i18n::t;
use model::voice::VoiceOp;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::LazyLock;

#[derive(Debug, PartialEq)]
pub struct Browser {
    name: &'static str,
    path: PathBuf,
}

/// The browsers in the order in which they are taken, with their programs in
/// the folders of [`folders`].
#[cfg(not(any(windows, target_os = "macos")))]
const BROWSERS: [(&str, &[&str]); 3] = [
    ("Chrome", &["google-chrome-stable", "google-chrome", "com.google.Chrome"]),
    ("Chromium", &["chromium", "chromium-browser", "org.chromium.Chromium"]),
    ("Edge", &["microsoft-edge-stable", "microsoft-edge", "com.microsoft.Edge"]),
];
#[cfg(windows)]
const BROWSERS: [(&str, &[&str]); 3] = [
    ("Chrome", &["Google/Chrome/Application/chrome.exe"]),
    ("Chromium", &["Chromium/Application/chrome.exe"]),
    ("Edge", &["Microsoft/Edge/Application/msedge.exe"]),
];
#[cfg(target_os = "macos")]
const BROWSERS: [(&str, &[&str]); 3] = [
    ("Chrome", &["Google Chrome.app/Contents/MacOS/Google Chrome"]),
    ("Chromium", &["Chromium.app/Contents/MacOS/Chromium"]),
    ("Edge", &["Microsoft Edge.app/Contents/MacOS/Microsoft Edge"]),
];

fn folders() -> Vec<PathBuf> {
    let var = |name| std::env::var_os(name).map(PathBuf::from);
    if cfg!(windows) {
        return ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"].into_iter().filter_map(var).collect();
    }
    let home = var("HOME");
    if cfg!(target_os = "macos") {
        return std::iter::once("/Applications".into()).chain(home.map(|h| h.join("Applications"))).collect();
    }
    let mut all: Vec<PathBuf> = var("PATH").map(|p| std::env::split_paths(&p).collect()).unwrap_or_default();
    // Programs of Flatpak, which are not on the path everywhere.
    all.extend(home.map(|h| h.join(".local/share/flatpak/exports/bin")));
    all.push("/var/lib/flatpak/exports/bin".into());
    all
}

fn installed(folders: &[PathBuf]) -> Option<Browser> {
    BROWSERS.iter().find_map(|(name, files)| {
        let path = files.iter().flat_map(|f| folders.iter().map(move |d| d.join(f))).find(|p| p.is_file())?;
        Some(Browser { name, path })
    })
}

/// Looked for once: one that is installed later is found by the next start. No
/// test opens a real one.
static BROWSER: LazyLock<Option<Browser>> = LazyLock::new(|| if cfg!(test) { None } else { installed(&folders()) });

/// What a click on a button for voice chat does.
#[derive(Debug, PartialEq)]
pub enum Way<'a> {
    Call,
    Web(&'a Browser),
    /// Nothing, for the reason in [`help`].
    None,
}

pub fn way(state: &Client) -> Way<'static> {
    way_with(state, BROWSER.as_ref())
}

fn way_with<'a>(state: &Client, browser: Option<&'a Browser>) -> Way<'a> {
    match browser {
        _ if state.voice_ready => Way::Call,
        Some(browser) => Way::Web(browser),
        None => Way::None,
    }
}

/// What has to be said beside a button that does not make a call.
pub fn help(way: &Way) -> Option<String> {
    match way {
        Way::Call => None,
        Way::Web(browser) => Some(t!("Opens Steam's web chat in {browser}. You sign in there once, and may have to choose the chat yourself.", browser = browser.name)),
        Way::None => Some(t!("Needs Chrome, Chromium or Edge: voice chat opens in Steam's web chat for now.").into()),
    }
}

/// The page for what `op` would do. Steam takes the id of 64 bits of a friend or
/// of a community group, and has no address for a chat of friends: there the
/// person chooses it. Without a sign-in the page of the chat forgets the id. The
/// page of the sign-in keeps it and goes on to the chat. Whether it leads
/// somebody who is signed in straight there was not tried with an account.
fn address(state: &Client, op: &VoiceOp) -> String {
    /// Where the ids of community groups begin.
    const GROUPS: u64 = 103_582_791_429_521_408;
    let place = match op {
        VoiceOp::CallFriend(friend) => format!("friend%2F{friend}"),
        VoiceOp::JoinRoom { group, .. } | VoiceOp::NewRoom { group } => {
            let clan = state.chat_groups.get(group).map_or(0, |g| g.clan_id);
            if clan == 0 { String::new() } else { format!("group%2F{}", GROUPS + clan as u64) }
        }
        _ => String::new(),
    };
    format!("https://steamcommunity.com/login/home/?goto=%2Fchat%2F{place}")
}

/// Begins a call or joins a channel, in Aurora or in the browser.
pub fn begin(ctx: &egui::Context, state: &Client, client: &impl Sender, op: VoiceOp) {
    let way = way(state);
    let lasts = matches!(way, Way::Web(_)) || matches!(op, VoiceOp::NewRoom { .. });
    if lasts && again(ctx, &op) {
        return;
    }
    match way {
        Way::Call => client.send(Command::Voice(op)),
        Way::Web(browser) => open(browser, &address(state, &op)),
        Way::None => {}
    }
}

/// Whether the same was asked for less than two seconds ago. A browser needs
/// that long to show its window and Steam to make a channel, so a second click
/// comes easily, and would open or make another one.
fn again(ctx: &egui::Context, op: &VoiceOp) -> bool {
    let (id, now) = (egui::Id::unique("steam-voice-begun"), ctx.input(|i| i.time));
    let last = ctx.data_mut(|d| d.get_temp::<(VoiceOp, f64)>(id).filter(|(last, _)| last == op));
    ctx.data_mut(|d| d.insert_temp(id, (op.clone(), now)));
    last.is_some_and(|(_, time)| now - time < 2.0)
}

/// Opens a page in a window without the bars of the browser.
fn open(browser: &Browser, url: &str) {
    let mut program = std::process::Command::new(&browser.path);
    match program.arg(format!("--app={url}")).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn() {
        // Somebody has to wait for it, or it stays in the list of processes.
        Ok(mut child) => _ = std::thread::spawn(move || child.wait()),
        Err(e) => tracing::warn!("voice: can't start {}: {e}", browser.path.display()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_browser_that_can_call_is_found() {
        let dir = std::env::temp_dir().join(format!("aurora-voice-web-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let folders = [dir.join("none"), dir.clone()];
        assert_eq!(installed(&folders), None);
        std::fs::write(dir.join("firefox"), "").unwrap();
        assert_eq!(installed(&folders), None, "Steam's page refuses it");
        // The first name of the last browser, then of the first one, which wins.
        for (name, files) in [BROWSERS[2], BROWSERS[0]] {
            let path = dir.join(files[0]);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, "").unwrap();
            assert_eq!(installed(&folders), Some(Browser { name, path }));
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn without_a_way_to_the_voice_servers_the_web_chat_opens() {
        let browser = Browser { name: "Chromium", path: "/bin/chromium".into() };
        let mut state = Client::default();
        assert_eq!(way_with(&state, None), Way::None);
        assert!(help(&Way::None).unwrap().contains("Chrome, Chromium or Edge"));
        assert_eq!(way_with(&state, Some(&browser)), Way::Web(&browser));
        assert!(help(&Way::Web(&browser)).unwrap().starts_with("Opens Steam's web chat in Chromium. "));
        state.voice_ready = true;
        assert_eq!(way_with(&state, Some(&browser)), Way::Call);
        assert_eq!(help(&Way::Call), None);
    }

    #[test]
    fn the_web_chat_has_an_address_for_friends_and_community_groups() {
        let mut state = Client::default();
        state.chat_groups.insert(7, model::ChatGroup { id: 7, clan_id: 4, ..Default::default() });
        state.chat_groups.insert(8, model::ChatGroup { id: 8, ..Default::default() });
        for (op, page) in [
            (VoiceOp::CallFriend(76_561_197_960_287_930), "friend%2F76561197960287930"),
            (VoiceOp::JoinRoom { group: 7, room: 3 }, "group%2F103582791429521412"),
            (VoiceOp::NewRoom { group: 7 }, "group%2F103582791429521412"),
            (VoiceOp::JoinRoom { group: 8, room: 3 }, ""),
        ] {
            assert_eq!(address(&state, &op), format!("https://steamcommunity.com/login/home/?goto=%2Fchat%2F{page}"));
        }
    }

    #[test]
    fn a_second_click_opens_no_second_window() {
        let ctx = egui::Context::default();
        let asks = |time: f64, op: VoiceOp| {
            ctx.run_ui(egui::RawInput { time: Some(time), ..Default::default() }, |_| {}).textures_delta.clear();
            again(&ctx, &op)
        };
        let (wren, nova) = (VoiceOp::CallFriend(2), VoiceOp::CallFriend(3));
        assert!(!asks(1.0, wren.clone()));
        // A key that is held asks many times a second.
        assert!(asks(1.3, wren.clone()) && asks(3.2, wren.clone()));
        assert!(!asks(3.4, nova), "somebody else");
        assert!(!asks(3.5, wren.clone()));
        assert!(!asks(5.6, wren), "it was closed, or never came");
    }
}
