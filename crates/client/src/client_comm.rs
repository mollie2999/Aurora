//! The other computers that are signed in to the account: which games they
//! have, and what Steam passes on to them (install, uninstall, downloads).
//!
//! Steam's client in this place talks to its engine. This uses the service
//! that its web pages use, so an answer can come later than there. Nobody has
//! tried it with a second computer yet.
//!
//! Each answer says how long to wait before the next question. Nothing is
//! asked on its own: a page that shows the other computers sends
//! [`crate::Command::LoadRemotePcs`] now and then, and only what is due goes
//! to Steam.

use crate::{Event, Sink};
use model::AppId;
use net::Connection;
use proto::webui::*;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};

/// Another computer that is signed in to the account.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Pc {
    /// Steam's number for its session. Never 0: without a number Steam takes
    /// the first desktop that it finds, which can be this one.
    pub id: u64,
    pub name: String,
    /// The games of the account there, installed or not. `None`: no answer yet.
    pub apps: Option<HashMap<AppId, RemoteApp>>,
    /// Why the last question got no answer.
    pub error: Option<String>,
}

/// A game on another computer.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RemoteApp {
    pub name: String,
    pub installed: bool,
    /// There is a version of it for the system there.
    pub available: bool,
    pub downloading: bool,
    pub paused: bool,
    pub uninstalling: bool,
    pub running: bool,
    /// Bytes that were fetched, and all of them.
    pub fetched: (u64, u64),
    /// Bytes that were written, and all of them.
    pub written: (u64, u64),
    /// What it takes on the disk.
    pub required: u64,
    /// Bytes per second.
    pub speed: u64,
    /// Its place in the queue, -1 when it is in none.
    pub queue: i32,
    /// When its update begins (Unix time), 0 when that isn't planned.
    pub scheduled: u64,
    /// How far it is in percent, 0 when only the bytes say so.
    pub percent: u32,
}

/// What a game does on another computer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Doing {
    /// It can be installed there.
    Absent,
    /// It isn't made for the system there.
    Unavailable,
    /// It is installed, and nothing goes on.
    Here,
    Running,
    Loading,
    Paused,
    /// Its download or its update has not begun, or waits for its turn.
    Waiting,
    Leaving,
}

impl RemoteApp {
    pub fn doing(&self) -> Doing {
        let queued = self.queue != -1;
        let behind = self.fetched.0 < self.fetched.1 || self.written.0 < self.written.1;
        if self.uninstalling {
            Doing::Leaving
        } else if self.downloading {
            Doing::Loading
        } else if self.running {
            Doing::Running
        } else if self.paused && (behind || queued) {
            Doing::Paused
        // A game that isn't there also has a size that is still to be fetched.
        } else if behind && (self.installed || queued || self.fetched.0 > 0) {
            Doing::Waiting
        } else if self.installed {
            Doing::Here
        } else if self.available {
            Doing::Absent
        } else {
            Doing::Unavailable
        }
    }

    /// How much of the download is there, 0 to 1.
    pub fn part(&self) -> f32 {
        let part = if self.percent > 0 { self.percent as f32 / 100.0 } else { self.fetched.0 as f32 / self.fetched.1.max(1) as f32 };
        part.min(1.0)
    }

    /// It changes by itself, so it is worth a look more often.
    fn moves(&self) -> bool {
        self.downloading || self.uninstalling
    }

    /// It runs, waits or changes: a state that ends sooner or later.
    fn passes(&self) -> bool {
        !matches!(self.doing(), Doing::Absent | Doing::Unavailable | Doing::Here)
    }

    fn read(a: &CClientCommGetClientAppListResponseAppData) -> Self {
        Self {
            name: a.app().to_string(),
            installed: a.installed(),
            available: a.available_on_platform.unwrap_or(true),
            downloading: a.num_downloading() > 0,
            paused: a.download_paused(),
            uninstalling: a.uninstalling(),
            running: a.running(),
            fetched: (a.bytes_downloaded(), a.bytes_to_download()),
            written: (a.bytes_staged(), a.bytes_to_stage()),
            required: a.bytes_required(),
            speed: a.bytes_download_rate().into(),
            queue: a.queue_position(),
            scheduled: a.rt_time_scheduled().into(),
            percent: a.update_percentage(),
        }
    }
}

/// What another computer is asked to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ask {
    Install(AppId),
    Uninstall(AppId),
    /// Download this game now, or go on with it.
    Resume(AppId),
    Pause(AppId),
    /// Let all downloads run, or stop them all.
    Downloads(bool),
}

/// Seconds between two questions when an answer doesn't say. The numbers are
/// those of Steam's own pages.
const LIST: u32 = 300;
const WAITS: Waits = Waits { full: 3600, changing: 60, updating: 10 };
/// Seconds until something is asked again after a failure.
const AGAIN: u32 = 60;

/// How long to wait for all games, for those that change, and for those while
/// one of them is downloaded or removed.
#[derive(Clone, Copy)]
struct Waits {
    full: u32,
    changing: u32,
    updating: u32,
}

/// The other computers of a session, and when each question is due.
pub(crate) struct Watch(Arc<Mutex<Known>>);

struct Known {
    /// The number of our own session, which Steam lists like the others.
    own: u64,
    /// When the list of computers is due.
    list: Instant,
    /// The list is on its way.
    busy: bool,
    pcs: Vec<Entry>,
}

struct Entry {
    pc: Pc,
    waits: Waits,
    /// When the list of all games is due, and the one of those that change.
    full: Instant,
    changing: Instant,
    /// Games to ask for by themselves: what they did may be over.
    ended: Vec<AppId>,
    /// When that may be done again for what doesn't change by itself.
    early: Instant,
    busy: bool,
}

fn after(seconds: u32) -> Instant {
    Instant::now() + Duration::from_secs(seconds.into())
}

/// Steam leaves a time out, or sends 0, when it has none to say.
fn or(seconds: u32, usual: u32) -> u32 {
    if seconds == 0 { usual } else { seconds }
}

impl Entry {
    fn new(id: u64) -> Self {
        let now = Instant::now();
        Self { pc: Pc { id, ..Default::default() }, waits: WAITS, full: now, changing: now, ended: Vec::new(), early: now, busy: false }
    }

    /// The list to ask for, in Steam's words, and the games when it is only for some.
    fn due(&mut self, now: Instant) -> Option<(&'static str, Vec<AppId>)> {
        if now >= self.full {
            Some(("none", Vec::new()))
        } else if !self.ended.is_empty() {
            Some(("none", std::mem::take(&mut self.ended)))
        } else {
            (now >= self.changing).then(|| ("changing", Vec::new()))
        }
    }

    fn wait(&mut self) {
        let moves = self.pc.apps.iter().flat_map(HashMap::values).any(RemoteApp::moves);
        self.changing = after(if moves { self.waits.updating } else { self.waits.changing });
    }

    /// `only`: the games that were asked for, none for all of them.
    fn take(&mut self, filter: &str, only: &[AppId], r: CClientCommGetClientAppListResponse) {
        self.waits = Waits {
            full: or(r.refetch_interval_sec_full(), WAITS.full),
            changing: or(r.refetch_interval_sec_changing(), WAITS.changing),
            updating: or(r.refetch_interval_sec_updating(), WAITS.updating),
        };
        self.pc.error = None;
        let news: HashMap<AppId, RemoteApp> = r.apps.iter().map(|a| (a.appid(), RemoteApp::read(a))).collect();
        if filter == "none" && only.is_empty() {
            self.pc.apps = Some(news);
            self.full = after(self.waits.full);
            self.early = after(self.waits.changing);
            // As in Steam, what changes is asked for right after it.
            self.changing = Instant::now();
            return;
        }
        let apps = self.pc.apps.get_or_insert_default();
        if filter == "none" {
            // Steam's pages never ask for single games. Should that not work, all of them tell.
            if only.iter().any(|id| !news.contains_key(id)) {
                self.full = self.full.min(self.early);
            }
        } else {
            // What runs, waits or is downloaded and is not among those that
            // change may be over, and this list does not say how it ended.
            // Whether it holds what only runs or waits is not known.
            let open = Instant::now() >= self.early;
            self.ended = apps.iter().filter(|(id, a)| (a.moves() || open && a.passes()) && !news.contains_key(id)).map(|(id, _)| *id).collect();
            if open && !self.ended.is_empty() {
                self.early = after(self.waits.changing);
            }
        }
        apps.extend(news);
        self.wait();
    }

    /// What Steam has passed on shows at once. The next answer tells the truth.
    fn expect(&mut self, ask: Ask) {
        let Some(apps) = &mut self.pc.apps else { return };
        let run = |a: &mut RemoteApp, on: bool| (a.downloading, a.paused) = (on, !on);
        match ask {
            Ask::Install(id) | Ask::Resume(id) => run(apps.entry(id).or_default(), true),
            Ask::Pause(id) => run(apps.entry(id).or_default(), false),
            Ask::Uninstall(id) => apps.entry(id).or_default().uninstalling = true,
            Ask::Downloads(false) => apps.values_mut().filter(|a| a.downloading).for_each(|a| run(a, false)),
            Ask::Downloads(true) => {
                let next = apps.values_mut().filter(|a| a.doing() == Doing::Paused).min_by_key(|a| a.queue as u32);
                next.into_iter().for_each(|a| run(a, true));
            }
        }
        self.changing = after(self.waits.updating);
    }
}

impl Watch {
    /// `own`: the number that Steam gave this session, 0 when it gave none.
    pub fn new(own: u64) -> Self {
        Self(Arc::new(Mutex::new(Known { own, list: Instant::now(), busy: false, pcs: Vec::new() })))
    }

    /// A page with the other computers is open: ask for what is due.
    pub fn look(&self, conn: &Connection, sink: &Sink) {
        look(&self.0, conn, sink);
    }

    /// Ask another computer for something, once. What gets no answer is not
    /// sent again: the computer may have done it all the same.
    pub fn ask(&self, conn: &Connection, sink: &Sink, pc: u64, ask: Ask) {
        // The list never has our own session in it, nor a number 0.
        let there = self.0.lock().unwrap().pcs.iter().any(|e| e.pc.id == pc);
        let (watch, conn, sink) = (Arc::downgrade(&self.0), conn.clone(), sink.clone());
        tokio::spawn(async move {
            let result = if there { send(&conn, pc, ask).await.map_err(|e| e.to_string()) } else { Err("This computer isn't signed in any more".into()) };
            if result.is_ok()
                && let Some(known) = watch.upgrade()
            {
                let mut known = known.lock().unwrap();
                known.pcs.iter_mut().filter(|e| e.pc.id == pc).for_each(|e| e.expect(ask));
                known.tell(&sink);
            }
            sink(Event::RemotePcAsked { pc, ask, result });
        });
    }
}

impl Known {
    fn tell(&self, sink: &Sink) {
        sink(Event::RemotePcs(self.pcs.iter().map(|e| e.pc.clone()).collect()));
    }

    /// The computers that Steam lists, without this one: neither our own
    /// session nor another client on this machine. As in Steam, what has no
    /// kind of device is no computer.
    fn take(&mut self, r: CClientCommGetAllClientLogonInfoResponse) {
        let here = [crate::machine_name(), auth::Device::default().name];
        let mut old = std::mem::take(&mut self.pcs);
        let others = r.sessions.iter().filter(|s| {
            let (id, name) = (s.client_instanceid(), s.machine_name().trim());
            id != 0 && id != self.own && s.device_type() != 0 && !here.iter().any(|h| h.eq_ignore_ascii_case(name))
        });
        let others: Vec<_> = others.collect();
        for (s, name) in others.iter().zip(names(&others)) {
            let id = s.client_instanceid();
            let known = old.iter().position(|e| e.pc.id == id).map(|at| old.swap_remove(at));
            let mut entry = known.unwrap_or_else(|| Entry::new(id));
            entry.pc.name = name;
            self.pcs.push(entry);
        }
        self.list = after(or(r.refetch_interval_sec(), LIST));
    }
}

/// A name for each computer that no other one has: a question about one of
/// them has nothing else to say which it is. What Steam calls it, else its
/// system or kind; where that is there twice, with the system and then with
/// the end of its number.
fn names(sessions: &[&CClientCommGetAllClientLogonInfoResponseSession]) -> Vec<String> {
    let own = |s: &CClientCommGetAllClientLogonInfoResponseSession| {
        // The kinds that Steam's pages name.
        let kind = match s.device_type() {
            544 => "Steam Deck",
            546 => "Steam Machine",
            _ => "PC",
        };
        [s.machine_name().trim(), s.os_name().trim(), kind].into_iter().find(|n| !n.is_empty()).unwrap_or_default().to_owned()
    };
    let mut names: Vec<String> = sessions.iter().map(|s| own(s)).collect();
    for step in 0..2 {
        let lower: Vec<String> = names.iter().map(|n| n.to_lowercase()).collect();
        for (i, (name, s)) in names.iter_mut().zip(sessions).enumerate() {
            let twice = lower.iter().filter(|n| **n == lower[i]).count() > 1;
            let more = if step == 0 { s.os_name().trim().to_owned() } else { format!("{:04}", s.client_instanceid() % 10_000) };
            if twice && !more.is_empty() && *name != more {
                *name = format!("{name} ({more})");
            }
        }
    }
    names
}

fn look(known: &Arc<Mutex<Known>>, conn: &Connection, sink: &Sink) {
    let now = Instant::now();
    let mut k = known.lock().unwrap();
    if !k.busy && now >= k.list {
        k.busy = true;
        tokio::spawn(read_list(Arc::downgrade(known), conn.clone(), sink.clone()));
    }
    for e in k.pcs.iter_mut().filter(|e| !e.busy) {
        if let Some((filter, only)) = e.due(now) {
            e.busy = true;
            tokio::spawn(read_apps(Arc::downgrade(known), conn.clone(), sink.clone(), e.pc.id, filter, only));
        }
    }
}

async fn read_list(watch: Weak<Mutex<Known>>, conn: Connection, sink: Sink) {
    let answer = conn.call("ClientComm.GetAllClientLogonInfo#1", &CClientCommGetAllClientLogonInfoRequest {}).await;
    // Signed out, or connected anew: this answer is about the session before.
    let Some(known) = watch.upgrade() else { return };
    let mut k = known.lock().unwrap();
    k.busy = false;
    match answer {
        Ok(r) => {
            k.take(r);
            k.tell(&sink);
        }
        Err(e) => {
            tracing::warn!("the other computers of the account: {e}");
            k.list = after(AGAIN);
        }
    }
    drop(k);
    look(&known, &conn, &sink);
}

async fn read_apps(watch: Weak<Mutex<Known>>, conn: Connection, sink: Sink, pc: u64, filter: &'static str, only: Vec<AppId>) {
    // Steam's pages also ask for facts about the computer. They hold its
    // network addresses, and nothing here shows them.
    let req = CClientCommGetClientAppListRequest { fields: Some("games".into()), filters: Some(filter.into()), client_instanceid: Some(pc), filter_appids: only.clone(), ..Default::default() };
    let answer = conn.call("ClientComm.GetClientAppList#1", &req).await;
    let Some(known) = watch.upgrade() else { return };
    let mut k = known.lock().unwrap();
    let Some(e) = k.pcs.iter_mut().find(|e| e.pc.id == pc) else { return };
    e.busy = false;
    match answer {
        Ok(r) => e.take(filter, &only, r),
        Err(why) => {
            tracing::warn!("the games on another computer: {why}");
            // It may have signed out: 21 is NotLoggedOn, 16 Timeout.
            let gone = matches!(why, net::Error::EResult(21 | 16, _));
            e.pc.error = Some(why.to_string());
            let next = after(AGAIN);
            (e.full, e.changing) = (if filter == "none" { next } else { e.full }, next);
            if gone {
                k.list = Instant::now();
            }
        }
    }
    k.tell(&sink);
    drop(k);
    look(&known, &conn, &sink);
}

async fn send(conn: &Connection, pc: u64, ask: Ask) -> net::Result<()> {
    let client_instanceid = Some(pc);
    let update = |app_id, on: bool| CClientCommSetClientAppUpdateStateRequest {
        appid: Some(app_id),
        // From steamapi.xpaw.me: no file of Steam's client uses this call.
        action: Some(on.into()),
        client_instanceid,
    };
    match ask {
        Ask::Install(id) => {
            let req = CClientCommInstallClientAppRequest { appid: Some(id), client_instanceid };
            conn.call::<_, CClientCommInstallClientAppResponse>("ClientComm.InstallClientApp#1", &req).await?;
        }
        Ask::Uninstall(id) => {
            let req = CClientCommUninstallClientAppRequest { appid: Some(id), client_instanceid };
            conn.call::<_, CClientCommUninstallClientAppResponse>("ClientComm.UninstallClientApp#1", &req).await?;
        }
        Ask::Resume(id) => {
            conn.call::<_, CClientCommSetClientAppUpdateStateResponse>("ClientComm.SetClientAppUpdateState#1", &update(id, true)).await?;
        }
        Ask::Pause(id) => {
            conn.call::<_, CClientCommSetClientAppUpdateStateResponse>("ClientComm.SetClientAppUpdateState#1", &update(id, false)).await?;
        }
        Ask::Downloads(on) => {
            let req = CClientCommEnableOrDisableDownloadsRequest { client_instanceid, enable: Some(on) };
            conn.call::<_, CClientCommEnableOrDisableDownloadsResponse>("ClientComm.EnableOrDisableDownloads#1", &req).await?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use net::Packet;
    use prost::Message;
    use proto::CMsgProtoBufHeader;
    use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};

    const GAME: AppId = 620;
    type App = CClientCommGetClientAppListResponseAppData;
    type Session = CClientCommGetAllClientLogonInfoResponseSession;

    /// A signed-in session whose Steam is the test itself.
    struct Bench {
        conn: Connection,
        sent: UnboundedReceiver<Vec<u8>>,
        sink: Sink,
        events: UnboundedReceiver<Event>,
        watch: Watch,
    }

    impl Bench {
        fn new(own: u64) -> Self {
            let (conn, sent) = Connection::loopback();
            conn.set_session(1, 1);
            let (tx, events) = unbounded_channel();
            Self { conn, sent, sink: Arc::new(move |e| _ = tx.send(e)), events, watch: Watch::new(own) }
        }

        fn look(&self) {
            self.watch.look(&self.conn, &self.sink);
        }

        /// What went to Steam, once the tasks have nothing left to do.
        async fn sent(&mut self) -> Vec<Packet> {
            for _ in 0..20 {
                tokio::task::yield_now().await;
            }
            std::iter::from_fn(|| self.sent.try_recv().ok()).map(|b| Packet::decode(&b).unwrap().unwrap()).collect()
        }

        /// The one call that was made, without its version, and its body.
        async fn call(&mut self) -> (String, Packet) {
            let mut sent = self.sent().await;
            assert_eq!(sent.len(), 1, "{:?}", sent.iter().map(|p| p.header.target_job_name().to_owned()).collect::<Vec<_>>());
            let p = sent.remove(0);
            (p.header.target_job_name().trim_start_matches("ClientComm.").trim_end_matches("#1").to_owned(), p)
        }

        async fn answer(&mut self, p: Packet, code: i32, body: impl Message) {
            let header = CMsgProtoBufHeader { jobid_target: p.header.jobid_source, eresult: Some(code), ..Default::default() };
            self.conn.receive(Packet { header, body: body.encode_to_vec(), ..p });
            tokio::task::yield_now().await;
        }

        /// The computers as the last event had them.
        async fn pcs(&mut self) -> Vec<Pc> {
            for _ in 0..20 {
                tokio::task::yield_now().await;
            }
            std::iter::from_fn(|| self.events.try_recv().ok()).filter_map(|e| if let Event::RemotePcs(pcs) = e { Some(pcs) } else { None }).last().expect("no news")
        }

        /// So many seconds go by.
        fn pass(&self, seconds: u64) {
            let by = Duration::from_secs(seconds);
            let mut k = self.watch.0.lock().unwrap();
            k.list -= by;
            for e in &mut k.pcs {
                (e.full, e.changing, e.early) = (e.full - by, e.changing - by, e.early - by);
            }
        }

        /// One other computer with these games.
        async fn with(apps: Vec<App>) -> Self {
            let mut b = Self::new(5);
            b.look();
            let (_, p) = b.call().await;
            b.answer(p, 1, list(vec![session(7, "attic", 1)])).await;
            let (_, p) = b.call().await;
            b.answer(p, 1, games(apps)).await;
            // Those that change are asked for at once.
            let (_, p) = b.call().await;
            b.answer(p, 1, games(vec![])).await;
            assert!(b.sent().await.is_empty());
            b
        }
    }

    fn session(id: u64, name: &str, device: i32) -> Session {
        Session { client_instanceid: Some(id), machine_name: Some(name.into()), device_type: Some(device), ..Default::default() }
    }

    fn list(sessions: Vec<Session>) -> CClientCommGetAllClientLogonInfoResponse {
        CClientCommGetAllClientLogonInfoResponse { sessions, refetch_interval_sec: None }
    }

    fn games(apps: Vec<App>) -> CClientCommGetClientAppListResponse {
        CClientCommGetClientAppListResponse { apps, ..Default::default() }
    }

    fn game(installed: bool) -> App {
        App { appid: Some(GAME), app: Some("Portal 2".into()), installed: Some(installed), available_on_platform: Some(true), ..Default::default() }
    }

    fn asked_for(p: &Packet) -> (u64, String) {
        let m: CClientCommGetClientAppListRequest = p.body().unwrap();
        assert_eq!((m.fields(), m.include_client_info), ("games", None));
        (m.client_instanceid(), m.filters().to_owned())
    }

    /// The games that the list was asked for, none for all of them.
    fn only(p: &Packet) -> Vec<AppId> {
        p.body::<CClientCommGetClientAppListRequest>().unwrap().filter_appids
    }

    #[tokio::test]
    async fn a_state_does_not_outlive_its_end() {
        let state = |change: fn(&mut App)| {
            let mut app = game(true);
            change(&mut app);
            app
        };
        let running = state(|a| a.running = Some(true));
        let queued = state(|a| (a.bytes_to_download, a.queue_position) = (Some(9), Some(0)));
        let paused = state(|a| (a.bytes_to_download, a.download_paused, a.queue_position) = (Some(9), Some(true), Some(0)));
        // Steam's list of what changes never has them, and it may not know how to tell of one game alone.
        for (app, alone) in [(running.clone(), true), (queued, true), (paused, true), (running, false)] {
            let mut b = Bench::with(vec![app.clone()]).await;
            let (mut seen, mut whole) = (None, 0);
            for minute in 1..=20 {
                // After ten minutes it is over there.
                let now = if minute > 10 { game(true) } else { app.clone() };
                b.pass(60);
                b.look();
                loop {
                    let sent = b.sent().await;
                    if sent.is_empty() {
                        break;
                    }
                    for p in sent {
                        if p.header.target_job_name().contains("LogonInfo") {
                            b.answer(p, 1, list(vec![session(7, "attic", 1)])).await;
                            continue;
                        }
                        let all = asked_for(&p).1 == "none" && only(&p).is_empty();
                        whole += u32::from(all);
                        let known = all || only(&p) == [GAME] && alone;
                        b.answer(p, 1, games(if known { vec![now.clone()] } else { vec![] })).await;
                    }
                }
                if b.watch.0.lock().unwrap().pcs[0].pc.apps.as_ref().unwrap()[&GAME].doing() == Doing::Here {
                    seen = Some(minute);
                    break;
                }
            }
            assert!(seen.is_some_and(|m| m == 11 || !alone && m == 12), "{seen:?}");
            assert_eq!(whole, if alone { 0 } else { seen.unwrap() / 2 }, "all games are asked for only when one alone can't be");
        }
    }

    #[test]
    fn each_computer_has_a_name_of_its_own() {
        let named = |list: &[(u64, &str, &str, i32)]| {
            let sessions: Vec<Session> = list.iter().map(|(id, name, os, kind)| Session { os_name: Some((*os).into()), ..session(*id, name, *kind) }).collect();
            names(&sessions.iter().collect::<Vec<_>>())
        };
        assert_eq!(named(&[(7, " attic ", "Windows 11", 1), (8, "deck", "", 544)]), ["attic", "deck"]);
        assert_eq!(named(&[(7, "", "Windows 11", 1), (8, "", "", 544), (9, " ", "", 1)]), ["Windows 11", "Steam Deck", "PC"]);
        assert_eq!(named(&[(7, "attic", "Windows 11", 1), (8, "ATTIC", "Arch Linux", 1), (9, "deck", "", 544)]), ["attic (Windows 11)", "ATTIC (Arch Linux)", "deck"]);
        assert_eq!(named(&[(71234, "attic", "Windows 11", 1), (80005, "attic", "Windows 11", 1)]), ["attic (Windows 11) (1234)", "attic (Windows 11) (0005)"]);
        assert_eq!(named(&[(71234, "", "", 1), (80005, "", "", 1)]), ["PC (1234)", "PC (0005)"]);
    }

    #[tokio::test]
    async fn two_computers_and_never_this_one() {
        let mut b = Bench::new(5);
        b.look();
        b.look();
        let (method, p) = b.call().await;
        assert_eq!((method.as_str(), p.body.len()), ("GetAllClientLogonInfo", 0));
        let own_name = crate::machine_name().to_uppercase();
        let sessions = vec![
            session(5, "other name", 1),
            session(6, &own_name, 1),
            session(7, " attic ", 1),
            session(8, "deck", 544),
            session(9, "a page", 0),
            session(0, "no number", 1),
            session(10, &auth::Device::default().name, 1),
        ];
        b.answer(p, 1, list(sessions)).await;
        let asked = b.sent().await;
        assert_eq!(asked.iter().map(asked_for).collect::<Vec<_>>(), [(7, "none".into()), (8, "none".into())]);
        let pcs = b.pcs().await;
        assert_eq!(pcs.iter().map(|p| (p.id, p.name.as_str(), p.apps.is_none())).collect::<Vec<_>>(), [(7, "attic", true), (8, "deck", true)]);

        // The second one answers first, the other not at all.
        let [first, second] = asked.try_into().unwrap();
        b.answer(second, 1, games(vec![game(true)])).await;
        b.answer(first, 16, games(vec![])).await;
        let pcs = b.pcs().await;
        assert_eq!((pcs[0].apps.is_none(), pcs[0].error.is_some()), (true, true));
        assert_eq!(pcs[1].apps.as_ref().unwrap()[&GAME].doing(), Doing::Here);
        // It may have signed out, so the list is asked for again, once.
        let again: Vec<_> = b.sent().await.iter().map(|p| p.header.target_job_name().to_owned()).collect();
        assert_eq!(again, ["ClientComm.GetClientAppList#1", "ClientComm.GetAllClientLogonInfo#1"]);
        assert!(b.sent().await.is_empty());
    }

    #[tokio::test]
    async fn no_other_computer_is_an_empty_list() {
        let mut b = Bench::new(5);
        b.look();
        let (_, p) = b.call().await;
        b.answer(p, 1, list(vec![session(5, "x", 1)])).await;
        assert!(b.pcs().await.is_empty());
        b.look();
        assert!(b.sent().await.is_empty());
        // Steam says no: nothing changes, and it is asked again a minute later.
        b.pass(300);
        b.look();
        let (_, p) = b.call().await;
        b.answer(p, 15, list(vec![])).await;
        b.pass(59);
        b.look();
        assert!(b.sent().await.is_empty() && b.events.try_recv().is_err());
        b.pass(1);
        b.look();
        assert_eq!(b.call().await.0, "GetAllClientLogonInfo");
    }

    #[tokio::test]
    async fn the_answers_say_when_to_ask_again() {
        let mut b = Bench::new(5);
        b.look();
        let (_, p) = b.call().await;
        b.answer(p, 1, CClientCommGetAllClientLogonInfoResponse { refetch_interval_sec: Some(1000), ..list(vec![session(7, "attic", 1)]) }).await;
        let waits = |apps| CClientCommGetClientAppListResponse {
            refetch_interval_sec_full: Some(700),
            refetch_interval_sec_changing: Some(90),
            refetch_interval_sec_updating: Some(20),
            ..games(apps)
        };
        for filter in ["none", "changing"] {
            let (_, p) = b.call().await;
            assert_eq!(asked_for(&p), (7, filter.into()));
            b.answer(p, 1, waits(vec![game(true)])).await;
        }
        // Nothing is asked while no page looks, however long that takes.
        b.pass(89);
        b.look();
        assert!(b.sent().await.is_empty());
        b.pass(1);
        assert!(b.sent().await.is_empty(), "no page is open");
        b.look();
        let (_, p) = b.call().await;
        assert_eq!(asked_for(&p).1, "changing");
        // It is downloaded now: every 20 seconds.
        b.answer(p, 1, waits(vec![App { num_downloading: Some(1), bytes_downloaded: Some(1), bytes_to_download: Some(4), ..game(false) }])).await;
        b.pass(19);
        b.look();
        assert!(b.sent().await.is_empty());
        b.pass(1);
        b.look();
        let (_, p) = b.call().await;
        assert_eq!((asked_for(&p).1.as_str(), b.pcs().await[0].apps.as_ref().unwrap()[&GAME].part()), ("changing", 0.25));
        // It is not among those that change any more: asked for by itself it says how it ended.
        b.answer(p, 1, waits(vec![])).await;
        let (_, p) = b.call().await;
        assert_eq!((asked_for(&p).1.as_str(), only(&p)), ("none", vec![GAME]));
        b.answer(p, 1, waits(vec![game(true)])).await;
        assert!(b.sent().await.is_empty());
        assert_eq!(b.pcs().await[0].apps.as_ref().unwrap()[&GAME].doing(), Doing::Here);
        // 700 seconds after the first answer the whole list is due, and after 1000 the computers.
        b.pass(590);
        b.look();
        let (_, p) = b.call().await;
        assert_eq!((asked_for(&p).1.as_str(), only(&p)), ("none", vec![]));
        b.pass(300);
        b.look();
        assert_eq!(b.call().await.0, "GetAllClientLogonInfo");
    }

    #[tokio::test]
    async fn each_request_names_the_computer() {
        let mut b = Bench::with(vec![game(false)]).await;
        // Fields by hand: number 620 is d2 04.
        for (ask, method, body) in [
            (Ask::Install(GAME), "InstallClientApp", vec![0x08, 0xec, 0x04, 0x10, 7]),
            (Ask::Uninstall(GAME), "UninstallClientApp", vec![0x08, 0xec, 0x04, 0x10, 7]),
            (Ask::Resume(GAME), "SetClientAppUpdateState", vec![0x08, 0xec, 0x04, 0x10, 1, 0x18, 7]),
            (Ask::Pause(GAME), "SetClientAppUpdateState", vec![0x08, 0xec, 0x04, 0x10, 0, 0x18, 7]),
            (Ask::Downloads(false), "EnableOrDisableDownloads", vec![0x08, 7, 0x10, 0]),
            (Ask::Downloads(true), "EnableOrDisableDownloads", vec![0x08, 7, 0x10, 1]),
        ] {
            b.watch.ask(&b.conn, &b.sink, 7, ask);
            let (name, p) = b.call().await;
            assert_eq!((name.as_str(), &p.body), (method, &body), "{ask:?}");
        }
        // Not this computer, none without a number, none that has gone.
        for pc in [5, 0, 99] {
            b.watch.ask(&b.conn, &b.sink, pc, Ask::Uninstall(GAME));
            assert!(b.sent().await.is_empty(), "{pc}");
            assert!(std::iter::from_fn(|| b.events.try_recv().ok()).any(|e| matches!(e, Event::RemotePcAsked { pc: p, result: Err(_), .. } if p == pc)));
        }
    }

    #[tokio::test]
    async fn what_steam_passed_on_shows_until_the_next_answer() {
        let mut b = Bench::with(vec![game(false)]).await;
        let doing = |pcs: Vec<Pc>| pcs[0].apps.as_ref().unwrap()[&GAME].doing();
        b.watch.ask(&b.conn, &b.sink, 7, Ask::Install(GAME));
        let (_, p) = b.call().await;
        b.answer(p, 1, CClientCommInstallClientAppResponse {}).await;
        assert_eq!(doing(b.pcs().await), Doing::Loading);
        b.pass(10);
        b.look();
        let (_, p) = b.call().await;
        assert_eq!(asked_for(&p).1, "changing");
        b.answer(p, 1, games(vec![App { download_paused: Some(true), queue_position: Some(0), ..game(false) }])).await;
        assert_eq!(doing(b.pcs().await), Doing::Paused);
        b.watch.ask(&b.conn, &b.sink, 7, Ask::Downloads(true));
        let (_, p) = b.call().await;
        b.answer(p, 1, CClientCommEnableOrDisableDownloadsResponse {}).await;
        assert_eq!(doing(b.pcs().await), Doing::Loading);
    }

    #[tokio::test]
    async fn nothing_is_sent_twice_after_a_failure_or_a_cut() {
        let mut b = Bench::with(vec![game(true)]).await;
        b.watch.ask(&b.conn, &b.sink, 7, Ask::Uninstall(GAME));
        let (_, p) = b.call().await;
        b.answer(p, 15, CClientCommUninstallClientAppResponse {}).await;
        assert!(b.sent().await.is_empty());
        let refused = |e: Event| matches!(e, Event::RemotePcAsked { pc: 7, ask: Ask::Uninstall(GAME), result: Err(_) });
        assert!(std::iter::from_fn(|| b.events.try_recv().ok()).any(refused));
        b.look();
        assert!(b.sent().await.is_empty(), "refused once is refused");

        // The connection is cut while the answer is awaited, and there is a new one.
        b.watch.ask(&b.conn, &b.sink, 7, Ask::Uninstall(GAME));
        b.call().await;
        let old = std::mem::replace(&mut b.conn, Connection::loopback().0);
        let (conn, sent) = Connection::loopback();
        conn.set_session(1, 1);
        (b.conn, b.sent, b.watch) = (conn, sent, Watch::new(5));
        drop(old);
        b.look();
        let (method, p) = b.call().await;
        assert_eq!(method, "GetAllClientLogonInfo");
        b.answer(p, 1, list(vec![session(7, "attic", 1)])).await;
        for _ in 0..2 {
            let (method, p) = b.call().await;
            assert_eq!(method, "GetClientAppList");
            b.answer(p, 1, games(vec![game(true)])).await;
        }
        assert!(b.sent().await.is_empty());
        // Without a connection it fails at once.
        b.watch.ask(&Connection::closed(), &b.sink, 7, Ask::Uninstall(GAME));
        assert!(b.sent().await.is_empty());
        let events: Vec<_> = std::iter::from_fn(|| b.events.try_recv().ok()).collect();
        assert!(events.iter().any(|e| matches!(e, Event::RemotePcAsked { result: Err(_), .. })));
    }

    #[test]
    fn a_game_does_what_its_numbers_say() {
        let a = |change: fn(&mut App)| {
            let mut app = game(false);
            change(&mut app);
            RemoteApp::read(&app).doing()
        };
        assert_eq!(a(|_| {}), Doing::Absent);
        assert_eq!(a(|a| a.available_on_platform = Some(false)), Doing::Unavailable);
        assert_eq!(a(|a| a.available_on_platform = None), Doing::Absent, "Steam didn't say");
        assert_eq!(a(|a| a.bytes_to_download = Some(9)), Doing::Absent, "the size of a game that isn't there");
        assert_eq!(a(|a| (a.bytes_to_download, a.queue_position) = (Some(9), Some(1))), Doing::Waiting);
        assert_eq!(a(|a| (a.bytes_to_download, a.installed) = (Some(9), Some(true))), Doing::Waiting);
        assert_eq!(a(|a| a.installed = Some(true)), Doing::Here);
        assert_eq!(a(|a| (a.installed, a.running) = (Some(true), Some(true))), Doing::Running);
        assert_eq!(a(|a| a.num_downloading = Some(1)), Doing::Loading);
        assert_eq!(a(|a| (a.download_paused, a.bytes_to_stage) = (Some(true), Some(9))), Doing::Paused);
        assert_eq!(a(|a| (a.download_paused, a.installed) = (Some(true), Some(true))), Doing::Here, "nothing is left to download");
        assert_eq!(a(|a| (a.uninstalling, a.installed) = (Some(true), Some(true))), Doing::Leaving);
    }
}
