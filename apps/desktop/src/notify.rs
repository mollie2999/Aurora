//! Notifications of the desktop (`org.freedesktop.Notifications`) for what
//! happens while the main window is hidden, and which news of a friend are
//! worth one. Linux only: elsewhere [`Notifier::send`] declines.

use crate::tray::TrayCmd;
use model::{AppId, Persona, PersonaState, SteamId};

/// A notification, and what a click on it opens.
#[derive(Debug, Clone)]
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub struct Notice {
    pub title: String,
    pub body: String,
    pub open: TrayCmd,
    /// Takes the place of the last one about the same thing, as in Steam.
    pub about: Option<About>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum About {
    /// The messages of a friend.
    Chat(SteamId),
    /// The messages of a group chat.
    GroupChat(u64),
    /// Where a friend is: online, in a game.
    Friend(SteamId),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FriendNews {
    CameOnline,
    /// `None`: a game Steam only gives a name for.
    Plays(Option<AppId>),
}

/// What changed for a friend, of the kinds asked for. A friend who comes online
/// in a game is one piece of news, not two. Nobody known before is news.
pub fn friend_news(old: Option<&Persona>, new: &Persona, online: bool, games: bool) -> Option<FriendNews> {
    let old = old?;
    if games && new.in_game() && (new.game_app_id, new.in_game()) != (old.game_app_id, old.in_game()) {
        return Some(FriendNews::Plays(new.game_app_id));
    }
    (online && old.state == PersonaState::Offline && new.state != PersonaState::Offline).then_some(FriendNews::CameOnline)
}

pub use imp::Notifier;

#[cfg(target_os = "linux")]
mod imp {
    use super::{About, Notice};
    use crate::tray::{TrayCmd, TrayEvent};
    use std::collections::HashMap;
    use std::pin::Pin;
    use std::sync::mpsc;
    use std::time::{Duration, Instant};
    use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
    use zbus::export::futures_core::Stream;
    use zbus::zvariant::Value;

    const SERVICE: &str = "org.freedesktop.Notifications";
    const PATH: &str = "/org/freedesktop/Notifications";
    const ICON: u32 = 64;
    /// Between two attempts to find a notification service.
    pub(super) const RETRY: Duration = Duration::from_millis(if cfg!(test) { 200 } else { 5000 });

    /// Sends from a thread of its own, started by the first notification and
    /// again by a later one after it ended.
    pub struct Notifier {
        clicks: mpsc::Sender<TrayEvent>,
        ctx: egui::Context,
        tx: Option<UnboundedSender<Notice>>,
        started: Option<Instant>,
    }

    impl Notifier {
        /// Clicks arrive as if they came from the tray's menu.
        pub fn new(clicks: mpsc::Sender<TrayEvent>, ctx: egui::Context) -> Self {
            Self { clicks, ctx, tx: None, started: None }
        }

        /// False when there was no notification service a moment ago. The notice
        /// that finds that out is lost: it takes an answer from the bus.
        pub fn send(&mut self, notice: Notice) -> bool {
            let notice = match self.tx.as_ref().map(|tx| tx.send(notice.clone())) {
                Some(Ok(())) => return true,
                _ if self.started.is_some_and(|at| at.elapsed() < RETRY) => return false,
                _ => notice,
            };
            self.started = Some(Instant::now());
            let (tx, rx) = unbounded_channel();
            let _ = tx.send(notice);
            let (clicks, ctx) = (self.clicks.clone(), self.ctx.clone());
            let spawned = std::thread::Builder::new().name("aurora-notify".into()).spawn(move || {
                let run = tokio::runtime::Builder::new_current_thread().enable_all().build().map(|rt| rt.block_on(serve(rx, clicks, ctx)));
                match run {
                    Ok(Ok(())) => {}
                    Ok(Err(e)) => tracing::warn!("no desktop notifications: {e}"),
                    Err(e) => tracing::warn!("no desktop notifications: {e}"),
                }
            });
            if let Err(e) = &spawned {
                tracing::warn!("no desktop notifications: {e}");
            }
            self.tx = Some(tx);
            spawned.is_ok()
        }
    }

    /// The body is markup for services that say so, and people write the texts.
    pub(super) fn escape(text: &str) -> String {
        text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
    }

    type Request = (&'static str, u32, &'static str, String, String, Vec<&'static str>, HashMap<&'static str, Value<'static>>, i32);

    pub(super) fn request(notice: &Notice, replaces: u32, markup: bool) -> Request {
        let body = if markup { escape(&notice.body) } else { notice.body.clone() };
        let icon = (ICON as i32, ICON as i32, ICON as i32 * 4, true, 8i32, 4i32, ui::brand::icon_rgba(ICON));
        // "default" is a click on the notification itself; -1: the desktop decides how long it stays.
        (i18n::BRAND, replaces, "", notice.title.clone(), body, vec!["default", ""], HashMap::from([("image-data", Value::new(icon))]), -1)
    }

    async fn next<S: Stream + Unpin>(stream: &mut S) -> Option<S::Item> {
        std::future::poll_fn(|cx| Pin::new(&mut *stream).poll_next(cx)).await
    }

    async fn reads_markup(proxy: &zbus::Proxy<'_>) -> zbus::Result<bool> {
        let abilities: Vec<String> = proxy.call("GetCapabilities", &()).await?;
        Ok(abilities.iter().any(|a| a == "body-markup"))
    }

    /// Ends when there is no service to talk to; a notice it refuses is only logged.
    async fn serve(mut rx: UnboundedReceiver<Notice>, clicks: mpsc::Sender<TrayEvent>, ctx: egui::Context) -> zbus::Result<()> {
        let conn = zbus::Connection::session().await?;
        let proxy = zbus::Proxy::new(&conn, SERVICE, PATH, SERVICE).await?;
        let mut owners = proxy.receive_owner_changed().await?;
        let mut markup = reads_markup(&proxy).await?;
        let mut signals = proxy.receive_all_signals().await?;
        let mut shown: HashMap<u32, (TrayCmd, Option<String>)> = HashMap::new();
        let mut last: HashMap<About, u32> = HashMap::new();
        loop {
            tokio::select! {
                // In this order, so that no id of a service that is gone goes to its successor.
                biased;
                owner = next(&mut owners) => {
                    let Some(owner) = owner else { return Ok(()) };
                    shown.clear();
                    last.clear();
                    if owner.is_some() {
                        markup = reads_markup(&proxy).await?;
                    }
                }
                signal = next(&mut signals) => {
                    let Some(signal) = signal else { return Ok(()) };
                    match signal.header().member().map(|m| m.as_str()) {
                        // Comes before the click it belongs to: with it, Wayland lets us raise the window.
                        Some("ActivationToken") => {
                            if let Ok((id, token)) = signal.body().deserialize::<(u32, String)>()
                                && let Some(entry) = shown.get_mut(&id)
                            {
                                entry.1 = Some(token);
                            }
                        }
                        Some("ActionInvoked") => {
                            if let Ok((id, _)) = signal.body().deserialize::<(u32, String)>()
                                && let Some((command, activation_token)) = shown.remove(&id)
                            {
                                let _ = clicks.send(TrayEvent { command, activation_token });
                                ctx.request_repaint_of(egui::ViewportId::ROOT);
                            }
                        }
                        Some("NotificationClosed") => {
                            if let Ok((id, _)) = signal.body().deserialize::<(u32, u32)>() {
                                shown.remove(&id);
                                last.retain(|_, shown| *shown != id);
                            }
                        }
                        _ => {}
                    }
                }
                notice = rx.recv() => {
                    let Some(notice) = notice else { return Ok(()) };
                    let replaces = notice.about.and_then(|about| last.get(&about).copied()).unwrap_or(0);
                    match proxy.call::<_, _, u32>("Notify", &request(&notice, replaces, markup)).await {
                        Ok(id) => {
                            shown.insert(id, (notice.open, None));
                            if let Some(about) = notice.about {
                                last.insert(about, id);
                            }
                        }
                        Err(e) => tracing::warn!("the desktop didn't show a notification: {e}"),
                    }
                }
            }
        }
    }
}

#[cfg(not(target_os = "linux"))]
mod imp {
    pub struct Notifier;

    impl Notifier {
        pub fn new(_clicks: std::sync::mpsc::Sender<crate::tray::TrayEvent>, _ctx: egui::Context) -> Self {
            Self
        }

        pub fn send(&mut self, _notice: super::Notice) -> bool {
            false
        }
    }
}

/// Runs `test` again on a bus of its own, so that it finds neither the services
/// of the session nor anybody to disturb. True in that second run.
#[cfg(all(test, target_os = "linux"))]
pub(crate) fn on_a_private_bus(test: &str) -> bool {
    use std::io::BufRead as _;
    use std::process::{Command, Stdio};

    if std::env::var_os("AURORA_PRIVATE_BUS").is_some() {
        return true;
    }
    let dir = std::env::temp_dir().join(format!("aurora-bus-{}-{}", std::process::id(), test.len()));
    std::fs::create_dir_all(&dir).unwrap();
    let config = dir.join("bus.conf");
    let rules = r#"<policy context="default"><allow send_destination="*"/><allow receive_sender="*"/><allow own="*"/></policy>"#;
    std::fs::write(&config, format!("<busconfig><type>session</type><listen>unix:dir={}</listen>{rules}</busconfig>", dir.display())).unwrap();
    let bus = Command::new("dbus-daemon").arg("--config-file").arg(&config).args(["--nofork", "--print-address"]).stdout(Stdio::piped()).spawn();
    let Ok(mut bus) = bus else {
        eprintln!("skipped: no dbus-daemon here");
        return false;
    };
    let mut address = String::new();
    std::io::BufReader::new(bus.stdout.take().unwrap()).read_line(&mut address).unwrap();
    let run = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", test, "--nocapture"])
        .env("AURORA_PRIVATE_BUS", "1")
        .env("DBUS_SESSION_BUS_ADDRESS", address.trim())
        .output()
        .unwrap();
    let _ = bus.kill();
    let _ = bus.wait();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(run.status.success(), "{}{}", String::from_utf8_lossy(&run.stdout), String::from_utf8_lossy(&run.stderr));
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn friends_make_news_once_and_only_of_the_kinds_asked_for() {
        use FriendNews::{CameOnline, Plays};
        let friend = |state, app| Persona { steam_id: 8, state, game_app_id: app, ..Default::default() };
        let (off, on, playing) = (friend(PersonaState::Offline, None), friend(PersonaState::Online, None), friend(PersonaState::Online, Some(620)));
        let both = |old: Option<&Persona>, new: &Persona| friend_news(old, new, true, true);

        // First heard of at sign-in: that isn't news.
        assert_eq!(both(None, &playing), None);
        assert_eq!(both(Some(&off), &on), Some(CameOnline));
        assert_eq!(both(Some(&on), &friend(PersonaState::Away, None)), None);
        assert_eq!(both(Some(&on), &off), None);
        assert_eq!(both(Some(&on), &playing), Some(Plays(Some(620))));
        assert_eq!(both(Some(&off), &playing), Some(Plays(Some(620))));
        assert_eq!(friend_news(Some(&off), &playing, true, false), Some(CameOnline));
        assert_eq!(friend_news(Some(&on), &playing, true, false), None);
        assert_eq!(friend_news(Some(&off), &on, false, true), None);
        // Still in the same game (a new status line), then another game, then none.
        let status = Persona { rich_status: Some("In a match".into()), ..playing.clone() };
        assert_eq!(both(Some(&playing), &status), None);
        assert_eq!(both(Some(&playing), &friend(PersonaState::Online, Some(570))), Some(Plays(Some(570))));
        assert_eq!(both(Some(&playing), &on), None);
        // A non-Steam game has a name only.
        assert_eq!(both(Some(&on), &Persona { game_name: Some("Chess".into()), ..on.clone() }), Some(Plays(None)));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn requests_have_the_service_signature_and_no_markup_from_people() {
        let notice = Notice { title: "Ferris <3".into(), body: "a < b & <a href='x'>c</a>".into(), open: TrayCmd::Friends, about: None };
        let msg = zbus::message::Message::method_call("/org/freedesktop/Notifications", "Notify").unwrap().build(&imp::request(&notice, 7, true)).unwrap();
        assert_eq!(msg.body().signature().to_string_no_parens(), "susssasa{sv}i");
        let (_, replaces, _, title, body, ..) = imp::request(&notice, 7, true);
        assert_eq!(replaces, 7);
        // The title is plain text for every service.
        assert_eq!(title, "Ferris <3");
        assert_eq!(body, "a &lt; b &amp; &lt;a href='x'&gt;c&lt;/a&gt;");
        assert_eq!(imp::request(&notice, 7, false).4, notice.body);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn notifications_survive_refusals_and_a_new_service() {
        use std::sync::mpsc::{Receiver, Sender, channel};
        use std::time::Duration;

        if !super::on_a_private_bus("notify::tests::notifications_survive_refusals_and_a_new_service") {
            return;
        }

        /// Reports each call as (body, replaced id), and numbers them from `next`.
        struct Service {
            next: u32,
            calls: Sender<(String, u32)>,
        }
        type Hints = std::collections::HashMap<String, zbus::zvariant::OwnedValue>;
        #[zbus::interface(name = "org.freedesktop.Notifications")]
        impl Service {
            fn get_capabilities(&self) -> Vec<String> {
                Vec::new()
            }
            #[allow(clippy::too_many_arguments)]
            fn notify(&mut self, _app: String, replaces: u32, _icon: String, _title: String, body: String, _actions: Vec<String>, _hints: Hints, _timeout: i32) -> zbus::fdo::Result<u32> {
                self.calls.send((body.clone(), replaces)).unwrap();
                if body == "refused" {
                    return Err(zbus::fdo::Error::LimitsExceeded("too many".into()));
                }
                self.next += 1;
                Ok(if replaces == 0 { self.next } else { replaces })
            }
        }
        const NAME: &str = "org.freedesktop.Notifications";
        const PATH: &str = "/org/freedesktop/Notifications";
        let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(1).enable_all().build().unwrap();
        let start = |next| -> (zbus::Connection, Receiver<(String, u32)>) {
            let (calls, seen) = channel();
            let bus = zbus::connection::Builder::session().unwrap().serve_at(PATH, Service { next, calls }).unwrap().name(NAME).unwrap();
            (rt.block_on(bus.build()).unwrap(), seen)
        };
        let get = |seen: &Receiver<(String, u32)>| seen.recv_timeout(Duration::from_secs(5)).expect("the service was called");
        let is = |body: &str, replaces: u32| (body.to_string(), replaces);
        let pause = || std::thread::sleep(imp::RETRY * 2);

        let (clicks, _clicked) = channel();
        let mut notifier = Notifier::new(clicks, egui::Context::default());
        let mut send = |body: &str, about| notifier.send(Notice { title: "Ferris".into(), body: body.into(), open: TrayCmd::Friends, about });
        let (chat, state) = (Some(About::Chat(8)), Some(About::Friend(8)));

        // Aurora starts before the service.
        send("nobody is there", None);
        pause();
        let (service, seen) = start(10);
        assert!(send("first", chat));
        assert_eq!(get(&seen), is("first", 0));
        // One place for the messages of a friend, another for their state.
        assert!(send("second", chat) && send("online", state) && send("third", chat));
        assert_eq!([get(&seen), get(&seen), get(&seen)], [is("second", 11), is("online", 0), is("third", 11)]);
        // One refusal isn't the end.
        assert!(send("refused", None) && send("after", None));
        assert_eq!([get(&seen), get(&seen)], [is("refused", 0), is("after", 0)]);
        // Closed: nothing to replace any more.
        rt.block_on(service.emit_signal(None::<&str>, PATH, NAME, "NotificationClosed", &(11u32, 2u32))).unwrap();
        pause();
        assert!(send("fourth", chat));
        assert_eq!(get(&seen), is("fourth", 0));

        // The service restarts, and its successor counts from the start again.
        rt.block_on(service.release_name(NAME)).unwrap();
        pause();
        send("nobody is there", chat);
        pause();
        let (_service, seen) = start(10);
        pause();
        assert!(send("fifth", chat));
        assert_eq!(get(&seen), is("fifth", 0));
    }
}
