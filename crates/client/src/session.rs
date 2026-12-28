//! The engine loop: idle -> connect -> authenticate -> logon -> online -> idle.

use crate::community_actions::{ClanRelationship, is_clan};
use crate::ipc::protocol::GameEvent;
use crate::workshop::Change;
use crate::{Command, Error, Event, Link, Sink, launch, offline, pics, store};
use auth::{Device, Guard, PendingAuth};
use model::{AppId, OwnedApp, Persona, PersonaState, Relationship, SteamId};
use net::{Connection, Packet, emsg, eresult};
use proto::*;
use std::collections::{HashMap, HashSet};
use std::time::Duration;
use tokio::sync::mpsc;

const PROTOCOL_VERSION: u32 = 65580;
pub(crate) const OS_TYPE_WIN11: u32 = 20;
/// Status | PlayerName | QueryPort | SourceID | Presence | LastSeen |
/// GameExtraInfo | GameDataBlob | RichPresence. Steam names a friend's lobby
/// only to those who ask for the game's details too. An answer replaces what
/// is known of a friend's game, so every request asks for the same.
pub(crate) const PERSONA_FLAGS: u32 = 1 | 2 | 4 | 8 | 16 | 64 | 256 | 512 | 4096;
/// PlayerName | Presence | ClanData, what Steam's client asks about a group.
const CLAN_FLAGS: u32 = 2 | 16 | 1024;

type Cmds = mpsc::UnboundedReceiver<Command>;

enum Login {
    Password { account: String, password: String },
    Qr,
    Saved(store::SavedAccount),
    /// Offline mode from the cached sign-in.
    Offline(store::SavedAccount),
}

#[derive(Default)]
struct StorageJobsInner {
    moving: HashMap<AppId, std::sync::Arc<local::manage::Progress>>,
    backing_up: HashMap<AppId, std::sync::Arc<local::manage::Progress>>,
    restoring: Option<(AppId, std::sync::Arc<local::manage::Progress>)>,
}

type SharedStorageJobs = std::sync::Arc<std::sync::Mutex<StorageJobsInner>>;

fn storage_busy(jobs: &SharedStorageJobs, app_id: AppId) -> bool {
    let g = jobs.lock().unwrap();
    g.moving.contains_key(&app_id)
        || g.backing_up.contains_key(&app_id)
        || g.restoring.as_ref().is_some_and(|(id, _)| *id == app_id)
}

/// The library folders of Steam, as they are now.
fn libraries(root: Option<&std::path::Path>) -> Vec<std::path::PathBuf> {
    let root = root.map(Into::into).or_else(local::find_steam_root);
    root.and_then(|root| local::library_folders(&root).ok()).unwrap_or_default()
}

/// What the official client was asked to install, until it has.
#[derive(Default)]
struct WithSteam {
    /// Requests that are still on their way to it.
    asking: u32,
    /// Somebody waits for the end already.
    watched: bool,
    /// Aurora's own download of the same game, which began since then.
    ours: Option<std::sync::Arc<depot::Progress>>,
}

type SharedWithSteam = std::sync::Arc<std::sync::Mutex<HashMap<AppId, WithSteam>>>;

/// Whether the official client has this game: `None` without a record of it,
/// `Some(false)` while it works on it.
fn has_installed(libraries: &[std::path::PathBuf], app_id: AppId) -> Option<bool> {
    libraries.iter().filter_map(|lib| local::installed_in(lib, app_id)).map(|g| g.state == model::InstallState::Installed).max()
}

impl WithSteam {
    /// Aurora installs the game itself, or has.
    fn ours(&self) -> bool {
        use std::sync::atomic::Ordering::Relaxed;
        self.ours.as_ref().is_some_and(|p| p.phase() == depot::Phase::Done || !p.ended.load(Relaxed) && !p.cancel.load(Relaxed))
    }
}

/// A request to install the game has reached the official client, or has not.
/// True for the one that waits for the end: there is one for each game.
fn asked_steam(with_steam: &SharedWithSteam, app_id: AppId, handed: bool) -> bool {
    let mut all = with_steam.lock().unwrap();
    let it = all.entry(app_id).or_default();
    it.asking = it.asking.saturating_sub(1);
    let first = handed && !it.watched;
    it.watched |= handed;
    if !it.watched && it.asking == 0 {
        all.remove(&app_id);
    }
    first
}

/// The official client works on a game that Aurora downloads too: both would
/// write into the same folder, so Aurora stops.
fn pause_for_steam(with_steam: &SharedWithSteam, app_id: AppId, sink: &Sink) {
    use std::sync::atomic::Ordering::Relaxed;
    let ours = with_steam.lock().unwrap().get(&app_id).filter(|w| w.ours()).and_then(|w| w.ours.clone());
    if ours.is_some_and(|p| !p.ended.load(Relaxed) && !p.paused.swap(true, Relaxed)) {
        sink(Event::Error("The official Steam client is installing this game too, so Aurora has paused its own download.".into()));
    }
}

/// Waits until the official client has installed the game. False when it has been
/// closed for twelve looks, a minute: it restarts itself for its own updates.
/// `works` is called for each look that finds it at work.
async fn steam_installs(app_id: AppId, libraries: impl Fn() -> Vec<std::path::PathBuf>, runs: impl Fn() -> bool, works: impl Fn(), every: Duration) -> bool {
    let mut gone = 0;
    while gone < 12 {
        tokio::time::sleep(every).await;
        match has_installed(&libraries(), app_id) {
            Some(true) => return true,
            Some(false) => works(),
            None => {}
        }
        gone = if runs() { 0 } else { gone + 1 };
    }
    false
}

/// A choice that Steam refused; the one from before comes back.
const NOT_SAVED: &str = "Steam didn't save your choice. Try again in a moment.";

fn spawn_storage_ticker(
    progress: std::sync::Arc<local::manage::Progress>,
    done: std::sync::Arc<std::sync::atomic::AtomicBool>,
    mut on_tick: impl FnMut(u64, u64) + Send + 'static,
) {
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_millis(200)).await;
            if done.load(std::sync::atomic::Ordering::Relaxed) {
                break;
            }
            let d = progress.done_bytes.load(std::sync::atomic::Ordering::Relaxed);
            let t = progress.total_bytes.load(std::sync::atomic::Ordering::Relaxed);
            on_tick(d, t);
        }
    });
}

/// Move something of a game to the library `to` on a thread of its own, and tell
/// how far it is. `size` is a guess until `work` knows better.
fn run_move(jobs: &SharedStorageJobs, sink: &Sink, app_id: AppId, to: std::path::PathBuf, size: u64, work: impl FnOnce(&local::manage::Progress) -> Vec<Event> + Send + 'static) {
    let progress = std::sync::Arc::new(local::manage::Progress::default());
    progress.total_bytes.store(size.max(1), std::sync::atomic::Ordering::Relaxed);
    jobs.lock().unwrap().moving.insert(app_id, progress.clone());
    sink(Event::MoveProgress { app_id, to: to.clone(), done_bytes: 0, total_bytes: size.max(1) });
    let done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let tick = sink.clone();
    spawn_storage_ticker(progress.clone(), done.clone(), move |done_bytes, total_bytes| {
        tick(Event::MoveProgress { app_id, to: to.clone(), done_bytes, total_bytes });
    });
    let (jobs, sink) = (jobs.clone(), sink.clone());
    tokio::task::spawn_blocking(move || {
        let events = work(&progress);
        done.store(true, std::sync::atomic::Ordering::Relaxed);
        jobs.lock().unwrap().moving.remove(&app_id);
        events.into_iter().for_each(|event| sink(event));
    });
}

/// The saves of a game that has moved wait in its new folder, and may be others
/// than the ones that were synced last.
fn saves_moved(result: &Result<local::manage::MoveReport, String>) {
    if let Ok(report) = result {
        offline::game_moved(report.app_id, &report.new_install_dir);
        // What downloads have left has moved along.
        let [from, to] = [&report.from_library, &report.to_library].map(|library| local::manage::download_traces(library, report.app_id));
        if std::fs::copy(&from, to).is_ok() {
            let _ = std::fs::remove_file(from);
        }
        if report.other_prefix {
            crate::cloud::forget_snapshots(report.app_id);
        }
    }
}

fn handle_storage_command(
    cmd: Command,
    jobs: &SharedStorageJobs,
    is_running: impl FnOnce(AppId) -> bool,
    is_downloading: impl FnOnce(AppId) -> bool,
    is_verifying: impl FnOnce(AppId) -> bool,
    playing: bool,
    sink: &Sink,
) -> Option<Command> {
    match cmd {
        Command::MoveGame { game, dest_library } => {
            let app_id = game.app_id;
            let tool = local::is_tool(app_id, &game.name);
            if tool && crate::tools::stays_with_steam(app_id) {
                sink(Event::MoveFinished { app_id, result: Err("Steam keeps this in its own folder.".into()) });
                return None;
            }
            if is_running(app_id) {
                sink(Event::MoveFinished { app_id, result: Err("Close the game before moving it.".into()) });
                return None;
            }
            if is_downloading(app_id) {
                sink(Event::MoveFinished { app_id, result: Err("Wait for the download to finish or cancel it before moving this game.".into()) });
                return None;
            }
            if is_verifying(app_id) || storage_busy(jobs, app_id) {
                sink(Event::MoveFinished { app_id, result: Err("Another file operation is already in progress for this game.".into()) });
                return None;
            }
            let Ok(saves) = cloud_lock(app_id).try_lock_owned() else {
                sink(Event::MoveFinished { app_id, result: Err("Steam Cloud is already syncing this game.".into()) });
                return None;
            };
            // Until a tool is there, no game starts with it.
            let changing = tool.then(|| crate::tools::Changing::start(app_id, crate::tools::MOVING));
            run_move(jobs, sink, app_id, dest_library.clone(), game.size_on_disk, move |progress| {
                // Any game may use a tool.
                let free = if tool { crate::tools::may_change(&game.library, app_id, launch::steam_running(), playing) } else { Ok(()) };
                let result = free.and_then(|()| {
                    if tool {
                        crate::tools::clear_runs(&game);
                    }
                    local::manage::move_game(&game, &dest_library, progress, &launch::in_use)
                });
                drop(changing);
                saves_moved(&result);
                drop(saves);
                vec![Event::MoveFinished { app_id, result }]
            });
            None
        }
        Command::SettleMoves { libraries } => {
            for cut_off in local::manage::cut_off_moves(&libraries) {
                let app_id = cut_off.app_id;
                let Ok(saves) = cloud_lock(app_id).try_lock_owned() else { continue };
                // Until it is clear where the game is, nothing else works on its files.
                jobs.lock().unwrap().moving.insert(app_id, Default::default());
                let (jobs, sink) = (jobs.clone(), sink.clone());
                tokio::task::spawn_blocking(move || {
                    let result = cut_off.settle(&launch::in_use);
                    result.iter().for_each(saves_moved);
                    drop(saves);
                    jobs.lock().unwrap().moving.remove(&app_id);
                    if let Some(result) = result {
                        sink(Event::MoveFinished { app_id, result });
                    }
                });
            }
            None
        }
        Command::BringSaves { app_id, install_dir, from, args } => {
            let game = local::library_of_install_dir(&install_dir).and_then(|library| local::installed_in(&library, app_id));
            let saves = cloud_lock(app_id).try_lock_owned().ok().filter(|_| !storage_busy(jobs, app_id) && !is_running(app_id));
            let (Some(game), Some(saves)) = (game, saves) else {
                sink(Event::MoveFinished { app_id, result: Err("Another file operation is already in progress for this game.".into()) });
                sink(Event::LaunchCancelled { app_id });
                return None;
            };
            run_move(jobs, sink, app_id, game.library.clone(), 1, move |progress| {
                let result = local::manage::bring_prefix(&game, &from, progress, &launch::in_use);
                if let Ok(left_behind) = &result {
                    left_behind.iter().for_each(|why| tracing::warn!("saves of {app_id}: {why}"));
                    crate::cloud::forget_snapshots(app_id);
                }
                drop(saves);
                match result {
                    Ok(_) => vec![Event::SavesBrought { app_id, install_dir, args }],
                    Err(why) => vec![Event::MoveFinished { app_id, result: Err(why) }, Event::LaunchCancelled { app_id }],
                }
            });
            None
        }
        Command::CancelMove { app_id } => {
            if let Some(p) = jobs.lock().unwrap().moving.get(&app_id) {
                p.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
            }
            None
        }
        Command::BackupGame { game, dest_dir } => {
            let app_id = game.app_id;
            if is_running(app_id) {
                sink(Event::BackupFinished { app_id, result: Err("Close the game before backing it up.".into()) });
                return None;
            }
            if is_downloading(app_id) {
                sink(Event::BackupFinished { app_id, result: Err("Wait for the download to finish before backing up this game.".into()) });
                return None;
            }
            if is_verifying(app_id) || storage_busy(jobs, app_id) {
                sink(Event::BackupFinished { app_id, result: Err("Another file operation is already in progress for this game.".into()) });
                return None;
            }
            let progress = std::sync::Arc::new(local::manage::Progress::default());
            progress.total_bytes.store(game.size_on_disk.max(1), std::sync::atomic::Ordering::Relaxed);
            jobs.lock().unwrap().backing_up.insert(app_id, progress.clone());
            sink(Event::BackupProgress { app_id, done_bytes: 0, total_bytes: game.size_on_disk.max(1) });
            let done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            let (p_tick, d_tick, s_tick) = (progress.clone(), done.clone(), sink.clone());
            spawn_storage_ticker(p_tick, d_tick, move |done_bytes, total_bytes| {
                s_tick(Event::BackupProgress { app_id, done_bytes, total_bytes });
            });
            let (jobs2, sink2) = (jobs.clone(), sink.clone());
            tokio::task::spawn_blocking(move || {
                let result = local::manage::backup_game(&game, &dest_dir, &progress);
                done.store(true, std::sync::atomic::Ordering::Relaxed);
                jobs2.lock().unwrap().backing_up.remove(&app_id);
                sink2(Event::BackupFinished { app_id, result });
            });
            None
        }
        Command::CancelBackup { app_id } => {
            if let Some(p) = jobs.lock().unwrap().backing_up.get(&app_id) {
                p.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
            }
            None
        }
        Command::RestoreGame { backup_dir, dest_library } => {
            if jobs.lock().unwrap().restoring.is_some() {
                sink(Event::RestoreFinished { result: Err("Another backup restore is already in progress.".into()) });
                return None;
            }
            let info = match local::manage::inspect_backup(&backup_dir) {
                Ok(i) => i,
                Err(e) => {
                    sink(Event::RestoreFinished { result: Err(e) });
                    return None;
                }
            };
            let app_id = info.app_id;
            if is_running(app_id) {
                sink(Event::RestoreFinished { result: Err("Close the game before restoring a backup for it.".into()) });
                return None;
            }
            if is_downloading(app_id) {
                sink(Event::RestoreFinished { result: Err("Wait for the download to finish before restoring a backup for this game.".into()) });
                return None;
            }
            if is_verifying(app_id) || storage_busy(jobs, app_id) {
                sink(Event::RestoreFinished { result: Err("Another file operation is already in progress for this game.".into()) });
                return None;
            }
            let progress = std::sync::Arc::new(local::manage::Progress::default());
            progress.total_bytes.store(info.total_bytes.max(1), std::sync::atomic::Ordering::Relaxed);
            jobs.lock().unwrap().restoring = Some((app_id, progress.clone()));
            let name = info.name.clone();
            sink(Event::RestoreProgress { app_id, name: name.clone(), done_bytes: 0, total_bytes: info.total_bytes.max(1) });
            let done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            let (p_tick, d_tick, s_tick, n_tick) = (progress.clone(), done.clone(), sink.clone(), name);
            spawn_storage_ticker(p_tick, d_tick, move |done_bytes, total_bytes| {
                s_tick(Event::RestoreProgress { app_id, name: n_tick.clone(), done_bytes, total_bytes });
            });
            let (jobs2, sink2) = (jobs.clone(), sink.clone());
            tokio::task::spawn_blocking(move || {
                let result = local::manage::restore_game(&backup_dir, &dest_library, &progress);
                done.store(true, std::sync::atomic::Ordering::Relaxed);
                jobs2.lock().unwrap().restoring = None;
                sink2(Event::RestoreFinished { result });
            });
            None
        }
        Command::CancelRestore => {
            if let Some((_, p)) = &jobs.lock().unwrap().restoring {
                p.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
            }
            None
        }
        other => Some(other),
    }
}

pub async fn run(mut cmds: Cmds, sink: Sink) {
    // A login command that arrived while another login was waiting.
    let mut next: Option<Command> = None;
    let storage: SharedStorageJobs = Default::default();
    loop {
        let cmd = match next.take() {
            Some(c) => c,
            None => match cmds.recv().await {
                Some(c) => c,
                None => return,
            },
        };
        let Some(cmd) = handle_storage_command(cmd, &storage, |_| false, |_| false, |_| false, false, &sink) else {
            continue;
        };
        let login = match cmd {
            Command::LoginPassword { account, password } => Login::Password { account, password },
            Command::LoginQr => Login::Qr,
            Command::LoginSaved { account } => match store::credentials(&account) {
                // No token in the credential store (none on this system, or
                // it was cleared): the password is needed again.
                Some(saved) if saved.refresh_token.is_empty() => {
                    sink(Event::LoginFailed(format!("The saved sign-in for {account} isn't available. Sign in with your password.")));
                    continue;
                }
                Some(saved) => Login::Saved(saved),
                None => {
                    sink(Event::LoginFailed(format!("No saved login for {account}")));
                    continue;
                }
            },
            Command::StartOffline { account } => match store::credentials(&account) {
                Some(saved) => Login::Offline(saved),
                None => {
                    sink(Event::LoginFailed(format!("No saved login for {account}")));
                    continue;
                }
            },
            Command::ForgetAccount { account } => {
                store::remove(&account);
                continue;
            }
            _ => continue,
        };
        // A saved login that can't reach Steam isn't a failed login: offer
        // offline mode instead, like Steam's "Connection error" window.
        let saved = match &login {
            Login::Saved(a) => Some(a.clone()),
            _ => None,
        };
        sink(Event::Connecting);
        match session(login, &mut cmds, &sink, &mut next, &storage).await {
            Ok(reason) => sink(Event::LoggedOut { reason }),
            Err(_) if next.is_some() => {} // replaced by a newer login
            Err(e) if saved.is_some() && is_network(&e) => {
                let Some(a) = saved else { continue };
                tracing::warn!("can't reach Steam for {}: {e}", a.account_name);
                let offline_ready = offline::load_account(a.steam_id).is_some();
                sink(Event::ConnectionError { account: a.account_name, message: e.to_string(), offline_ready });
            }
            Err(e) => sink(Event::LoginFailed(e.to_string())),
        }
    }
}

async fn connect_any() -> Result<(Connection, net::connection::Events), Error> {
    let servers = net::directory::websocket_servers().await?;
    let mut last = None;
    for server in servers.iter().take(4) {
        match tokio::time::timeout(Duration::from_secs(10), Connection::connect(server)).await {
            Ok(Ok(c)) => return Ok(c),
            Ok(Err(e)) => {
                tracing::warn!("{server}: {e}");
                last = Some(e);
            }
            Err(_) => {
                tracing::warn!("{server}: no answer");
                last = Some(net::Error::Timeout);
            }
        }
    }
    Err(last.unwrap_or(net::Error::NoServers).into())
}

/// Returns `Ok(reason)` once a logged-in session ends, `Err` if login failed.
/// The network failed (no connection, timeout, Steam down), as opposed to
/// Steam saying no to the login.
fn is_network(e: &Error) -> bool {
    match e {
        Error::Net(net::Error::EResult(code, _)) | Error::Auth(auth::Error::Net(net::Error::EResult(code, _))) => {
            // NoConnection, Timeout, ServiceUnavailable, TryAnotherCM.
            matches!(*code, 3 | 16 | eresult::SERVICE_UNAVAILABLE | eresult::TRY_ANOTHER_CM)
        }
        Error::Net(net::Error::Decode(_) | net::Error::Truncated) => false,
        Error::Net(_) | Error::Auth(auth::Error::Net(_)) => true,
        _ => false,
    }
}

/// Worth trying again later (while reconnecting): network trouble, or
/// Steam being busy. Anything else means the saved login is no good.
fn is_transient(e: &Error) -> bool {
    is_network(e) || matches!(e, Error::Net(net::Error::EResult(code, _)) if matches!(*code, eresult::FAIL | eresult::RATE_LIMIT_EXCEEDED | eresult::LOGIN_THROTTLED))
}

/// What a successful `ClientLogon` told us.
struct Logon {
    steam_id: SteamId,
    heartbeat: i32,
    cell_id: u32,
    public_ip: u32,
    /// Steam's number for this session among those of the account.
    instance: u64,
    /// The marks of the account, and the limits that it has.
    flags: u32,
    parental: Option<Vec<u8>>,
    /// Steam's clock, in seconds since 1970.
    time: u32,
}

/// `ClientLogon` with the saved refresh token, on a fresh connection.
async fn logon(conn: &Connection, events: &mut net::connection::Events, account: &store::SavedAccount) -> Result<Logon, Error> {
    let device = Device::default();
    conn.set_session(account.steam_id, 0);
    conn.send(
        emsg::CLIENT_LOGON,
        &CMsgClientLogon {
            protocol_version: Some(PROTOCOL_VERSION),
            client_os_type: Some(OS_TYPE_WIN11),
            client_language: Some("english".into()),
            should_remember_password: Some(true),
            account_name: Some(account.account_name.clone()),
            access_token: Some(account.refresh_token.clone()),
            machine_name: Some(device.name.clone()),
            chat_mode: Some(2),
            // Steam tells sessions on one account apart by this id: a second
            // sign-in with the same id replaces the first (error 34). Each run
            // of the app gets its own, like separate PCs; reconnecting keeps it,
            // so the new session replaces only our own old one.
            obfuscated_private_ip: Some(CMsgIpAddress {
                ip: Some(c_msg_ip_address::Ip::V4(logon_id() ^ 0xBAAD_F00D)),
            }),
            ..Default::default()
        },
    )?;
    let reply = wait_for(events, emsg::CLIENT_LOGON_RESPONSE).await?;
    let resp: CMsgClientLogonResponse = reply.body()?;
    if resp.eresult() != eresult::OK {
        if matches!(resp.eresult(), eresult::ACCESS_DENIED | eresult::INVALID_PASSWORD | eresult::EXPIRED) {
            store::remove(&account.account_name);
        }
        return Err(net::Error::EResult(resp.eresult(), String::new()).into());
    }
    let steam_id = reply.header.steamid.filter(|&s| s != 0).unwrap_or(account.steam_id);
    conn.set_session(steam_id, reply.header.client_sessionid());
    let public_ip = match resp.public_ip.as_ref().and_then(|ip| ip.ip.as_ref()) {
        Some(c_msg_ip_address::Ip::V4(v)) => *v,
        _ => 0,
    };
    Ok(Logon { steam_id, heartbeat: resp.heartbeat_seconds(), cell_id: resp.cell_id(), public_ip, instance: resp.client_instance_id(), flags: resp.account_flags(), parental: resp.parental_settings.clone(), time: resp.rtime32_server_time() })
}

/// A new connection and sign-in for a session that lost its connection.
async fn reconnect(account: store::SavedAccount) -> Result<(Connection, net::connection::Events, Logon), Error> {
    let (conn, mut events) = connect_any().await?;
    conn.send(emsg::CLIENT_HELLO, &CMsgClientHello { protocol_version: Some(PROTOCOL_VERSION) })?;
    let info = logon(&conn, &mut events, &account).await?;
    Ok((conn, events, info))
}

async fn session(login: Login, cmds: &mut Cmds, sink: &Sink, next: &mut Option<Command>, storage: &SharedStorageJobs) -> Result<String, Error> {
    if let Login::Offline(account) = &login {
        if offline::load_account(account.steam_id).is_none() {
            return Err(Error::Other("This account hasn't signed in online on this PC yet, so it can't start in offline mode.".into()));
        }
        return online(None, cmds, sink, account, storage).await;
    }
    let (conn, mut events) = connect_any().await?;
    conn.send(emsg::CLIENT_HELLO, &CMsgClientHello { protocol_version: Some(PROTOCOL_VERSION) })?;
    let device = Device::default();

    let account = match login {
        Login::Saved(saved) | Login::Offline(saved) => saved,
        Login::Qr => {
            let mut pending = auth::begin_qr(&conn, &device).await?;
            let Some(tokens) = guard_flow(&conn, &mut pending, cmds, sink, next).await? else {
                return Err(Error::Other("Login cancelled".into()));
            };
            store::SavedAccount {
                account_name: tokens.account_name,
                steam_id: tokens.steam_id,
                persona_name: String::new(),
                avatar_hash: None,
                persona_state: None,
                refresh_token: tokens.refresh_token,
                guard_data: tokens.guard_data,
            }
        }
        Login::Password { account, password } => {
            let guard_data = store::credentials(&account).and_then(|a| a.guard_data);
            let mut pending = auth::begin(&conn, &account, &password, guard_data, &device).await?;
            drop(password);
            let Some(tokens) = guard_flow(&conn, &mut pending, cmds, sink, next).await? else {
                return Err(Error::Other("Login cancelled".into()));
            };
            store::SavedAccount {
                account_name: if tokens.account_name.is_empty() { account } else { tokens.account_name },
                steam_id: tokens.steam_id,
                persona_name: String::new(),
                avatar_hash: None,
                persona_state: None,
                refresh_token: tokens.refresh_token,
                guard_data: tokens.guard_data,
            }
        }
    };

    let info = logon(&conn, &mut events, &account).await?;
    store::upsert(account.clone());
    online(Some((conn, events, info)), cmds, sink, &account, storage).await
}

/// A session that is signed in on `link`, or in offline mode without one.
#[cfg(all(test, target_os = "linux"))]
pub(crate) async fn signed_in(link: Option<(Connection, net::connection::Events)>, cmds: Cmds, sink: Sink, steam_id: SteamId) -> Result<String, Error> {
    signed_in_with(link, cmds, sink, steam_id, 0, None).await
}

/// The same for an account with these flags and limits.
#[cfg(all(test, target_os = "linux"))]
pub(crate) async fn signed_in_with(link: Option<(Connection, net::connection::Events)>, mut cmds: Cmds, sink: Sink, steam_id: SteamId, flags: u32, parental: Option<Vec<u8>>) -> Result<String, Error> {
    let account = store::SavedAccount {
        account_name: format!("tester{steam_id}"),
        steam_id,
        persona_name: String::new(),
        avatar_hash: None,
        persona_state: None,
        refresh_token: String::new(),
        guard_data: None,
    };
    let link = link.map(|(conn, events)| (conn, events, Logon { steam_id, heartbeat: 60, cell_id: 0, public_ip: 0, instance: 0, flags, parental, time: 0 }));
    online(link, &mut cmds, &sink, &account, &Default::default()).await
}

async fn guard_flow(
    conn: &Connection,
    pending: &mut PendingAuth,
    cmds: &mut Cmds,
    sink: &Sink,
    next: &mut Option<Command>,
) -> Result<Option<auth::Tokens>, Error> {
    let mut shown_url = pending.challenge_url.clone();
    if let Some(url) = &shown_url {
        sink(Event::QrChallenge { url: url.clone() });
    } else if pending.preferred() != Guard::None {
        sink(Event::GuardRequired { guards: pending.guards.clone() });
    }
    let mut tick = tokio::time::interval(pending.interval);
    loop {
        tokio::select! {
            _ = tick.tick() => {
                if let Some(t) = pending.poll(conn).await? {
                    return Ok(Some(t));
                }
                if pending.challenge_url != shown_url {
                    shown_url = pending.challenge_url.clone();
                    if let Some(url) = &shown_url {
                        sink(Event::QrChallenge { url: url.clone() });
                    }
                }
            }
            cmd = cmds.recv() => match cmd {
                Some(Command::SubmitCode(code)) => match pending.submit_code(conn, &code).await {
                    Ok(()) => {
                        if let Some(t) = pending.poll(conn).await? {
                            return Ok(Some(t));
                        }
                    }
                    Err(e) => sink(Event::GuardCodeRejected(e.to_string())),
                },
                Some(Command::CancelLogin) | None => return Ok(None),
                Some(c @ (Command::LoginPassword { .. } | Command::LoginSaved { .. } | Command::LoginQr)) => {
                    *next = Some(c);
                    return Ok(None);
                }
                Some(_) => {}
            }
        }
    }
}

async fn wait_for(events: &mut net::connection::Events, want: u32) -> Result<Packet, Error> {
    let deadline = tokio::time::sleep(Duration::from_secs(30));
    tokio::pin!(deadline);
    loop {
        tokio::select! {
            p = events.recv() => match p {
                Some(p) if p.emsg == want => return Ok(p),
                Some(p) if p.emsg == emsg::CLIENT_LOGGED_OFF => {
                    let off: CMsgClientLoggedOff = p.body()?;
                    return Err(net::Error::EResult(off.eresult(), String::new()).into());
                }
                Some(_) => {}
                None => return Err(net::Error::Disconnected.into()),
            },
            _ = &mut deadline => return Err(net::Error::Timeout.into()),
        }
    }
}

/// Held by whatever reads or changes the saves of a game on this computer: a
/// sync, or a move of the game. Accounts share these files, and detached tasks
/// can outlive their online session.
fn cloud_lock(app: AppId) -> std::sync::Arc<tokio::sync::Mutex<()>> {
    use std::sync::{Arc, LazyLock, Mutex, Weak};
    type Locks = HashMap<AppId, Weak<tokio::sync::Mutex<()>>>;
    static LOCKS: LazyLock<Mutex<Locks>> = LazyLock::new(Mutex::default);
    let mut locks = LOCKS.lock().unwrap();
    if let Some(lock) = locks.get(&app).and_then(Weak::upgrade) {
        return lock;
    }
    locks.retain(|_, lock| lock.strong_count() > 0);
    let lock = Arc::new(tokio::sync::Mutex::new(()));
    locks.insert(app, Arc::downgrade(&lock));
    lock
}

fn cloud_pending(me: SteamId) -> Event {
    Event::CloudPending(offline::cloud_pending(me).into_iter().map(|p| p.0).collect())
}

/// The games that Steam calls private. They are kept for a time without Steam.
fn private_apps(me: SteamId, list: Vec<AppId>) -> Event {
    offline::save_private_apps(me, &list);
    Event::PrivateApps(Some(list))
}

/// The saves of a game aren't ready for its start: the player is asked, or has
/// called the start off with `stop`.
fn hold_start(me: SteamId, report: model::CloudReport, args: crate::LaunchArgs, stop: &std::sync::atomic::AtomicBool, sink: &Sink) {
    sink(cloud_pending(me));
    let stopped = stop.load(std::sync::atomic::Ordering::Relaxed);
    sink(Event::CloudReport { report, held_launch: (!stopped).then_some(args) });
}

/// How often to ask Steam for new game builds while signed in.
const LIBRARY_REFRESH: Duration = Duration::from_secs(60 * 60);

/// How often to look whether a game that an earlier Aurora left running has
/// closed.
const LEFTOVER_CHECK: Duration = Duration::from_millis(if cfg!(test) { 100 } else { 30_000 });

/// Data the online loop keeps between messages.
struct Online {
    conn: Connection,
    me: SteamId,
    account: String,
    friends: HashMap<SteamId, Relationship>,
    /// Groups the account is in, is invited to or has asked to join.
    clans: HashMap<SteamId, ClanRelationship>,
    personas: HashMap<SteamId, Persona>,
    family: std::sync::Arc<FamilyGate>,
    /// Family View and the limits of a child.
    limits: crate::parental::Guard,
    /// Where the answers of Steam about them arrive.
    limits_tx: mpsc::UnboundedSender<Limits>,
    /// What pages have asked for while it was closed, see [`crate::parental::Guard::again`].
    again: std::collections::VecDeque<Command>,
    /// Kinds of content that the family keeps out of the community, for the sink.
    kept_out: std::sync::Arc<std::sync::Mutex<Vec<u32>>>,
    /// Who in the family plays what, as Steam last said.
    family_running: HashMap<AppId, Vec<SteamId>>,
    /// What only games ask about somebody's game: the query port of the server
    /// and the rich presence, as Steam last sent them.
    friend_games: HashMap<SteamId, (u16, Vec<(String, String)>)>,
    apps: HashMap<AppId, OwnedApp>,
    /// Games Aurora reports as playing on its own CM session (`(app_id, pid)`),
    /// in launch order. Excludes `HeadlessHost` and `OfficialSteam` launches.
    playing: Vec<(AppId, u32)>,
    /// Latest rich presence KV pairs per app (re-sent on CM reconnect / unblock).
    rich_presence: HashMap<AppId, Vec<(String, String)>>,
    /// Steam told us another session holds the playing lock (`ClientPlayingSessionState`).
    playing_blocked: bool,
    /// Process ids of games we started.
    running: HashMap<AppId, u32>,
    /// Per-game stop flags to cancel launch waits or post-exit grace immediately.
    stop_flags: HashMap<AppId, std::sync::Arc<std::sync::atomic::AtomicBool>>,
    cell_id: u32,
    /// Content host the player picked (a partner CDN), tried first.
    download_host: Option<String>,
    /// Games whose names we've looked up (not in the library).
    names_asked: std::collections::HashSet<AppId>,
    /// Your nicknames for people.
    nicknames: HashMap<SteamId, String>,
    /// Download region the player picked (overrides the login's region).
    download_cell: Option<u32>,
    /// Steam Cloud: where `userdata` is, and games the player turned it off for.
    steam_root: Option<std::path::PathBuf>,
    cloud_off: std::collections::HashSet<AppId>,
    /// Install folders of games we started (for the upload after they close).
    launched_dirs: HashMap<AppId, std::path::PathBuf>,
    /// Games that an earlier run of Aurora started and didn't see close. Their
    /// saves go up once they have.
    leftover: Vec<(AppId, std::path::PathBuf)>,
    /// Those that an earlier Aurora has started under limits. Their time counts too.
    limited_open: Vec<(AppId, std::path::PathBuf)>,
    /// A task looks when they close.
    watching: bool,
    /// Starts that wait for Steam Cloud, each with the flag that calls it off.
    /// The flag is gone once the wait is over.
    starts: HashMap<AppId, std::sync::Weak<std::sync::atomic::AtomicBool>>,
    queue: std::collections::VecDeque<crate::download::InstallRequest>,
    active: Option<(AppId, std::sync::Arc<depot::Progress>)>,
    with_steam: SharedWithSteam,
    /// The running download's request, kept so it can be saved and resumed.
    active_req: Option<crate::download::InstallRequest>,
    /// Downloads that have failed. Their files stay until they are taken off the list.
    failed: HashMap<AppId, crate::download::InstallRequest>,
    /// Unfinished downloads from the last run were put back in the queue.
    downloads_restored: bool,
    /// The library came from Steam this session (not just the saved copy
    /// shown at start-up). Installs wait for it: the saved depot info may be
    /// out of date.
    apps_fresh: bool,
    /// The tools that Steam lists for Linux, once it has told.
    tools: Vec<crate::tools::Tool>,
    /// Games that start on what there is, until the next sign-in.
    without_tools: HashSet<AppId>,
    /// Owned packages and their access tokens, as Steam last sent them.
    licenses: Vec<pics::License>,
    /// Games that the account has given up since. Those licenses still bring them,
    /// so they are left out of the library until Steam sends new ones.
    gone: std::sync::Arc<std::sync::Mutex<HashSet<AppId>>>,
    /// The library being asked from Steam (again after a failure), stopped
    /// when a newer request, a new connection or a sign-out replaces it.
    library_load: tokio::task::JoinSet<()>,
    /// The broadcast on show: asks for it and tells Steam that it is watched.
    broadcast: tokio::task::JoinSet<()>,
    /// Questions to the Market. They stop with the session: the prices are in
    /// the currency of its wallet, and many take minutes.
    prices: tokio::task::JoinSet<()>,
    /// Games whose files are being verified, with the check's progress.
    verifying: HashMap<AppId, std::sync::Arc<local::manage::Progress>>,
    limit_kbps: u64,
    concurrency: u32,
    refresh_token: String,
    /// Short-lived web token for steamcommunity.com (memory only).
    web: crate::market::WebCache,
    /// Aurora's window for Steam's web pages. It closes with the session, unless
    /// a payment runs in it.
    web_window: crate::web_window::Window,
    web_views: crate::web_view::Views,
    /// When to ask for what a payment changes, see [`Command::MaybePaid`].
    maybe_paid: Option<tokio::time::Instant>,
    inventory_reads: InventoryReads,
    /// Pipe that games with our steamclient DLL talk to.
    ipc: crate::ipc::Server,
    /// Each running game's token on that pipe.
    launch_tokens: HashMap<AppId, String>,
    launch_layouts: HashMap<AppId, std::sync::Arc<tokio::sync::Mutex<crate::input_config::LaunchLayout>>>,
    /// Games we read non-Xbox controllers for (see pads.rs).
    pad_users: HashSet<AppId>,
    /// Games backed by OS virtual Xbox 360 pads (`app_id -> include_xbox`).
    vpad_users: HashMap<AppId, bool>,
    /// Games the official Steam client runs (anti-cheat), by install folder.
    official: HashMap<AppId, std::path::PathBuf>,
    /// Games stopped because their Steam DRM refused our steamclient: Play
    /// starts them again (on Valve's engine) once they've closed.
    drm_relaunch: std::collections::HashSet<AppId>,
    /// Two-letter country of this connection.
    country: String,
    /// The wallet's Steam currency code, once known (prices and cart country).
    wallet_currency: Option<i32>,
    /// The wallet's country; empty until Steam has named it.
    wallet_country: std::sync::Arc<std::sync::Mutex<String>>,
    /// Auth session tickets for games with our steamclient.
    auth: crate::ipc::SharedAuth,
    /// Online, offline mode or reconnecting.
    link: Link,
    /// The player wants to be online (false after "Go offline").
    want_online: bool,
    /// The reconnect running now was a "Go online" from offline mode.
    from_offline: bool,
    /// Bumped for every new connection (tells stale checks apart).
    generation: u64,
    /// When Steam last sent anything (to spot a connection gone silent).
    last_rx: std::time::Instant,
    probing: bool,
    /// The status the player chose (set again after reconnecting
    /// and at the next sign-in).
    persona_state: PersonaState,
    /// Games running while not connected: (start, in offline mode).
    unconnected_play: HashMap<AppId, (u64, bool)>,
    /// The running download was paused because the connection dropped.
    auto_paused: bool,
    /// The player paused all downloads.
    held: bool,
    /// Automatic downloads are allowed (the "Automatic updates" setting). When
    /// off, downloads aren't resumed by themselves on startup.
    auto_downloads: bool,
    /// What updates that run by themselves keep to, and whether it is one of
    /// their hours now.
    update_rules: crate::download::UpdateRules,
    updates_open: bool,
    /// The games that are being moved, backed up or restored.
    storage: SharedStorageJobs,
    /// The offline cache needs writing; when it was last written.
    cache_dirty: bool,
    cache_saved: std::time::Instant,
    active_groups: crate::chat_groups::ActiveGroups,
    /// Groups whose chat was asked for and has not come yet.
    clan_chats: std::sync::Arc<std::sync::Mutex<HashSet<SteamId>>>,
    voice: crate::voice::Voice,
    /// Games compiling their shaders before launch; set to skip the rest.
    shader_jobs: HashMap<AppId, std::sync::Arc<std::sync::atomic::AtomicBool>>,
    /// What was asked for the pages of games, and in which language.
    pages: crate::game_page::Asked,
    /// The other computers of the account.
    remote_pcs: crate::client_comm::Watch,
    pages_language: String,
    /// Games whose new Proton prefix was set up this session (once, even if
    /// it didn't take; see `launch::prefix_setup`).
    prefix_setups: std::collections::HashSet<AppId>,
    /// Games whose prefix is being set up or whose install scripts run.
    preparing: HashSet<AppId>,
}

/// Seconds before reconnect attempt `n` (1, 2, …), like Steam: quick at
/// first, then at most once a minute.
fn backoff(attempt: u32) -> u32 {
    match attempt {
        0 | 1 => 2,
        n => (5u32 << (n - 2).min(4)).min(60),
    }
}

fn unix_now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// The hour on the clock of this computer, 0 to 23.
fn local_hour() -> u8 {
    (local_day().1 / 60) as u8
}

/// The day of the week on the clock of this computer, 0 for Sunday, and the
/// minutes since midnight.
pub(crate) fn local_day() -> (u32, u32) {
    #[cfg(unix)]
    {
        let now = unix_now() as libc::time_t;
        // SAFETY: `tm` is plain data that the call fills in; both pointers are valid.
        let mut tm = unsafe { std::mem::zeroed::<libc::tm>() };
        if !unsafe { libc::localtime_r(&now, &mut tm) }.is_null() {
            return (tm.tm_wday.clamp(0, 6) as u32, (tm.tm_hour.clamp(0, 23) * 60 + tm.tm_min.clamp(0, 59)) as u32);
        }
    }
    #[cfg(windows)]
    {
        // SYSTEMTIME: eight numbers of 16 bits. The third is the day of the week,
        // the fifth the hour and the sixth the minute.
        unsafe extern "system" {
            fn GetLocalTime(out: *mut [u16; 8]);
        }
        let mut now = [0; 8];
        // SAFETY: the call fills in the eight numbers.
        unsafe { GetLocalTime(&mut now) };
        return (now[2].min(6).into(), u32::from(now[4].min(23)) * 60 + u32::from(now[5].min(59)));
    }
    #[allow(unreachable_code)]
    { ((unix_now() / 86_400 + 4) as u32 % 7, (unix_now() / 60 % 1440) as u32) }
}

/// A packet stream that never delivers anything (while not connected).
fn quiet_events() -> (mpsc::UnboundedSender<Packet>, net::connection::Events) {
    mpsc::unbounded_channel()
}

/// What Steam has answered about the limits of the account.
enum Limits {
    Settings(Result<Vec<u8>, String>),
    /// Steam has looked at a PIN that nothing here can tell is right.
    Pin { session_id: String, token: Result<model::Secret, i32> },
    /// These minutes of this day didn't get to Steam.
    NotSent((u32, u32)),
}

/// The next command. What was put off goes first.
async fn next(again: &mut std::collections::VecDeque<Command>, cmds: &mut Cmds) -> Option<Command> {
    match again.pop_front() {
        Some(cmd) => Some(cmd),
        None => cmds.recv().await,
    }
}

/// How often the time of the running games is counted.
const MINUTE: Duration = Duration::from_millis(if cfg!(test) { 100 } else { 60_000 });

/// How a server message ends the session.
enum Ended {
    /// Signed out for good (logged off, replaced): back to sign-in.
    Logout(String),
    /// Steam dropped us for a reason that passes (maintenance, busy server).
    Dropped,
}

/// The signed-in session, connected or not. `link` is `None` for offline
/// mode: everything comes from the cache saved at the last sign-in. A lost
/// connection doesn't end it: running games and the UI carry on while it
/// reconnects in the background.
async fn online(
    link: Option<(Connection, net::connection::Events, Logon)>,
    cmds: &mut Cmds,
    sink: &Sink,
    account: &store::SavedAccount,
    storage: &SharedStorageJobs,
) -> Result<String, Error> {
    launch::repair_registry();
    let (ipc_server, mut ipc_rx) = crate::ipc::Server::start();
    // Put Valve's steamclient back in the registry however this session ends.
    struct RestoreRegistry;
    impl Drop for RestoreRegistry {
        fn drop(&mut self) {
            launch::swap_restore_now();
        }
    }
    let _restore = RestoreRegistry;
    let offline_start = link.is_none();
    // Keeps the quiet stream open while not connected.
    let mut quiet_tx: Option<mpsc::UnboundedSender<Packet>> = None;
    let (conn, mut events, info) = match link {
        Some(l) => l,
        None => {
            let (tx, rx) = quiet_events();
            quiet_tx = Some(tx);
            (Connection::closed(), rx, Logon { steam_id: account.steam_id, heartbeat: 9, cell_id: 0, public_ip: 0, instance: 0, flags: 0, parental: None, time: 0 })
        }
    };
    // Publish family snapshots and accepted preferences in order.
    let family_gate = std::sync::Arc::new(FamilyGate::default());
    let me = info.steam_id;
    // Kinds of content that the family keeps out of the community.
    let kept_out: std::sync::Arc<std::sync::Mutex<Vec<u32>>> = Default::default();
    let screened: Sink = {
        let (sink, kept_out) = (sink.clone(), kept_out.clone());
        std::sync::Arc::new(move |mut event| {
            crate::parental::screen(&kept_out.lock().unwrap(), &mut event);
            sink(event);
        })
    };
    let sink = &screened;
    let cache = offline::load_account(me);
    let mut limits = crate::parental::Guard::open(me, cache.as_ref().is_some_and(|c| c.limited));
    let ask_limits = !offline_start && limits.signed_in(info.parental.as_deref(), info.flags, info.time);
    // Until now the limits of the account before this one held for them.
    limits.tell_others(limits.clock());
    let (limits_tx, mut limits_rx) = mpsc::unbounded_channel::<Limits>();
    *kept_out.lock().unwrap() = limits.now().no_community().to_vec();
    // Before anything that they could close.
    sink(Event::Parental(limits.now().clone()));
    if !offline_start {
        sink(Event::LoggedIn { steam_id: me, account: account.account_name.clone() });
    }
    let mut st = Online {
        conn: conn.clone(),
        me,
        account: account.account_name.clone(),
        friends: HashMap::new(),
        clans: HashMap::new(),
        personas: HashMap::new(),
        family: family_gate.clone(),
        limits,
        limits_tx,
        again: Default::default(),
        kept_out,
        family_running: HashMap::new(),
        friend_games: HashMap::new(),
        apps: HashMap::new(),
        playing: Vec::new(),
        rich_presence: HashMap::new(),
        playing_blocked: false,
        running: HashMap::new(),
        stop_flags: HashMap::new(),
        cell_id: info.cell_id,
        download_cell: None,
        names_asked: Default::default(),
        nicknames: Default::default(),
        download_host: None,
        steam_root: None,
        cloud_off: Default::default(),
        launched_dirs: HashMap::new(),
        leftover: offline::cloud_open(me),
        limited_open: offline::limited_open(me),
        watching: false,
        starts: HashMap::new(),
        queue: Default::default(),
        active_req: None,
        failed: HashMap::new(),
        downloads_restored: false,
        apps_fresh: false,
        tools: Vec::new(),
        without_tools: HashSet::new(),
        licenses: Vec::new(),
        gone: Default::default(),
        library_load: Default::default(),
        broadcast: Default::default(),
        prices: Default::default(),
        verifying: HashMap::new(),
        active: None,
        with_steam: Default::default(),
        limit_kbps: 0,
        concurrency: 16,
        refresh_token: account.refresh_token.clone(),
        web: Default::default(),
        web_window: Default::default(),
        web_views: Default::default(),
        maybe_paid: None,
        inventory_reads: Default::default(),
        ipc: ipc_server,
        launch_tokens: HashMap::new(),
        launch_layouts: HashMap::new(),
        pad_users: HashSet::new(),
        vpad_users: HashMap::new(),
        official: HashMap::new(),
        drm_relaunch: Default::default(),
        country: String::new(),
        wallet_currency: None,
        wallet_country: Default::default(),
        auth: crate::ipc::Auth::new(info.public_ip),
        link: if offline_start { Link::Offline } else { Link::Online },
        want_online: !offline_start,
        generation: 0,
        last_rx: std::time::Instant::now(),
        probing: false,
        // From the store: `account` lacks it after a password or QR sign-in.
        persona_state: starting_status(startup_status(), store::find(&account.account_name).and_then(|a| a.persona_state)),
        unconnected_play: HashMap::new(),
        auto_paused: false,
        held: false,
        auto_downloads: true,
        update_rules: Default::default(),
        updates_open: true,
        storage: storage.clone(),
        cache_dirty: false,
        cache_saved: std::time::Instant::now(),
        active_groups: Default::default(),
        clan_chats: Default::default(),
        voice: crate::voice::Voice::spawn(sink.clone()),
        shader_jobs: Default::default(),
        pages: Default::default(),
        remote_pcs: crate::client_comm::Watch::new(info.instance),
        pages_language: String::new(),
        prefix_setups: Default::default(),
        preparing: Default::default(),
        from_offline: false,
    };
    let (dl_tx, mut dl_rx) = mpsc::unbounded_channel::<(AppId, Result<String, String>)>();
    let (apps_tx, mut apps_rx) = mpsc::unbounded_channel::<Vec<OwnedApp>>();
    let (tools_tx, mut tools_rx) = mpsc::unbounded_channel::<Vec<crate::tools::Tool>>();
    let (exit_tx, mut exit_rx) = mpsc::unbounded_channel::<(AppId, Option<std::path::PathBuf>)>();
    // Launches that waited for a Steam Cloud download.
    let (launch_tx, mut launch_rx) = mpsc::unbounded_channel::<(AppId, std::path::PathBuf, crate::LaunchArgs)>();
    // Launches that waited for Workshop downloads (Steam Cloud comes next).
    let (ws_tx, mut ws_rx) = mpsc::unbounded_channel::<(AppId, std::path::PathBuf, crate::LaunchArgs)>();
    // Launches that waited for their shaders to compile.
    let (sh_tx, mut sh_rx) = mpsc::unbounded_channel::<(AppId, std::path::PathBuf, crate::LaunchArgs)>();
    // Verifications that ended.
    let (vf_tx, mut vf_rx) = mpsc::unbounded_channel::<(AppId, local::manage::VerifyReport)>();
    // Reconnect attempts, and checks of a connection that went quiet.
    let (rc_tx, mut rc_rx) = mpsc::unbounded_channel::<Result<(Connection, net::connection::Events, Logon), Error>>();
    let (probe_tx, mut probe_rx) = mpsc::unbounded_channel::<(u64, bool)>();
    // Time to send the saves that wait, and games of [`Online::leftover`] that have closed.
    let (flush_tx, mut flush_rx) = mpsc::unbounded_channel::<()>();
    let (closed_tx, mut closed_rx) = mpsc::unbounded_channel::<Vec<(AppId, std::path::PathBuf)>>();
    let mut retry_at: Option<tokio::time::Instant> = None;
    let mut connecting = false;
    let mut hb = tokio::time::interval(Duration::from_secs(info.heartbeat.clamp(5, 60) as u64));
    hb.tick().await;
    let mut library_tick = tokio::time::interval_at(tokio::time::Instant::now() + LIBRARY_REFRESH, LIBRARY_REFRESH);
    library_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

    let mut minute = tokio::time::interval(MINUTE);
    minute.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    if ask_limits {
        st.read_limits();
    }

    if offline_start {
        match cache {
            Some(cache) => st.start_offline(cache, sink),
            None => return Err(Error::Other("No offline data for this account".into())),
        }
    } else {
        sink(Event::Link(Link::Online));
        st.connected(sink);
        // Show the library saved at the last sign-in right away, like Steam;
        // the fresh one from Steam replaces it in a few seconds.
        if let Some(cache) = cache.filter(|c| !c.apps.is_empty()) {
            tracing::info!("showing the saved library ({} apps) while Steam sends the current one", cache.apps.len());
            st.keep_apps(&cache.apps);
            st.show_apps(sink);
        }
        // Play time and stats from an earlier offline run go to Steam now.
        st.flush_offline(sink);
    }
    st.send_offline_lists(sink);

    // The connection is gone: carry on without it and try again soon.
    macro_rules! lost {
        ($why:expr) => {{
            tracing::warn!("lost the connection to Steam: {}", $why);
            let (tx, rx) = st.drop_connection(sink, false);
            events = rx;
            quiet_tx = Some(tx);
            retry_at = Some(tokio::time::Instant::now() + Duration::from_secs(backoff(1) as u64));
        }};
    }

    // The last step before a game starts, like Steam's "Processing Vulkan
    // shaders": compile its shaders (Linux). Games the official client runs
    // get Steam's own.
    macro_rules! launch_now {
        ($app_id:expr, $install_dir:expr, $args:expr) => {{
            let (app_id, install_dir, args): (AppId, std::path::PathBuf, crate::LaunchArgs) = ($app_id, $install_dir, $args);
            let app = st.apps.get(&app_id);
            let mode = app.map(|app| st.game_launch_mode(app, &install_dir, args.controller));
            if let Err(e) = launch::safe_connect_args(&args.connect) {
                sink(Event::Error(e));
            } else if !st.running.contains_key(&app_id)
                && app.zip(mode.as_ref()).is_some_and(|(app, mode)| launch::needs_anti_cheat_warning(app, &install_dir, mode))
            {
                sink(Event::AntiCheatWarning { app_id, install_dir, args, skip_cloud: true });
                st.launch_given_up(app_id, sink);
            } else if let Some(why) = st.waits_for_tools(app_id, &install_dir, &args, true) {
                sink(why);
                st.launch_given_up(app_id, sink);
            } else {
            // Steam's download and shader settings as chosen in Aurora,
            // before anything of Steam's starts for this game.
            if !st.shader_jobs.contains_key(&app_id) && !st.running.contains_key(&app_id) {
                launch::apply_steam_prefs();
            }
            // First launch: the game's install script (registry keys,
            // anti-cheat setup…), like Steam's "Running install script".
            // The official client runs its own.
            let busy = st.running.contains_key(&app_id) || st.shader_jobs.contains_key(&app_id);
            let starts_here = !matches!(mode, Some(crate::LaunchMode::OfficialSteam { .. }));
            let script = app.filter(|_| !busy && starts_here).and_then(|a| crate::installscript::pending(a, &install_dir));
            // First launch in a new Proton prefix, no install script to
            // create it: set it up so our steamclient answers from the start.
            #[cfg(not(windows))]
            let setup = app
                .filter(|_| mode == Some(crate::LaunchMode::Aurora) && script.is_none() && !busy && !st.prefix_setups.contains(&app_id))
                .and_then(|a| launch::prefix_setup(a, &install_dir));
            #[cfg(windows)]
            let setup: Option<std::process::Command> = None;
            if let Some(mut cmd) = setup {
                st.prefix_setups.insert(app_id);
                st.preparing.insert(app_id);
                sink(Event::InstallScript { app_id, step: Some("Proton setup".into()) });
                let (sink, tx) = (sink.clone(), launch_tx.clone());
                tokio::task::spawn_blocking(move || {
                    let started = std::time::Instant::now();
                    match launch::run_quietly(&mut cmd, Duration::from_secs(180)) {
                        Ok(()) => tracing::info!("Proton prefix for {app_id} set up in {:.1}s", started.elapsed().as_secs_f32()),
                        Err(e) => tracing::warn!("Proton prefix setup for {app_id}: {e}"),
                    }
                    sink(Event::InstallScript { app_id, step: None });
                    let _ = tx.send((app_id, install_dir, args));
                });
            } else if let Some(p) = script {
                st.preparing.insert(app_id);
                sink(Event::InstallScript { app_id, step: Some(String::new()) });
                let (sink, tx) = (sink.clone(), launch_tx.clone());
                tokio::task::spawn_blocking(move || {
                    crate::installscript::run(p, |s| sink(Event::InstallScript { app_id, step: Some(s.to_string()) }));
                    sink(Event::InstallScript { app_id, step: None });
                    // Back through launch_now: shaders, then the game.
                    let _ = tx.send((app_id, install_dir, args));
                });
            } else {
            #[cfg(not(windows))]
            {
                let pending = app.filter(|_| !busy && starts_here)
                    .and_then(|_| crate::shaders::pending(&install_dir, app_id));
                match pending {
                    // Already compiling: Play again doesn't start it twice.
                    _ if st.shader_jobs.contains_key(&app_id) => {}
                    Some(p) => {
                        let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
                        st.shader_jobs.insert(app_id, cancel.clone());
                        sink(Event::ShaderCompile { app_id, done: 0, total: 0 });
                        let (sink, tx) = (sink.clone(), sh_tx.clone());
                        tokio::task::spawn_blocking(move || {
                            let mut last = None;
                            let result = crate::shaders::compile(&p, &cancel, |done, total| {
                                if last != Some((done, total)) {
                                    last = Some((done, total));
                                    sink(Event::ShaderCompile { app_id, done, total });
                                }
                            });
                            if let Err(e) = result {
                                tracing::warn!("shaders for {app_id}: {e}");
                            }
                            sink(Event::ShaderCompileDone { app_id });
                            let _ = tx.send((app_id, install_dir, args));
                        });
                    }
                    None => st.launch_or_give_up(app_id, &install_dir, &args, sink, &exit_tx),
                }
            }
            #[cfg(windows)]
            st.launch_or_give_up(app_id, &install_dir, &args, sink, &exit_tx);
            }
            }
        }};
    }

    // Launch with Steam Cloud first, like Steam: say that the game is about to
    // start and bring down newer saves (see `cloud_game`). Games the official
    // client runs get its own cloud sync.
    macro_rules! launch_cloud {
        ($app_id:expr, $install_dir:expr, $args:expr) => {{
            let (app_id, install_dir, args): (AppId, std::path::PathBuf, crate::LaunchArgs) = ($app_id, $install_dir, $args);
            if let Err(e) = launch::safe_connect_args(&args.connect) {
                sink(Event::Error(e));
            } else {
                let sync = st.apps.get(&app_id).is_some_and(|app| st.game_launch_mode(app, &install_dir, args.controller).uses_aurora_cloud());
                match st.cloud_target(app_id, &install_dir).filter(|_| sync) {
                    // Offline: play with the saves on this PC; they go up once online.
                    Some(_) if st.link != Link::Online && !st.running.contains_key(&app_id) => {
                        sink(Event::CloudSkipped { app_id });
                        launch_now!(app_id, install_dir, args);
                    }
                    Some(target) if !st.running.contains_key(&app_id) => {
                        let Some(stop) = st.new_start(app_id) else {
                            sink(Event::Error("Steam Cloud is already syncing this game.".into()));
                            continue;
                        };
                        let lock = cloud_lock(app_id);
                        let (conn, sink, tx, me) = (st.conn.clone(), sink.clone(), launch_tx.clone(), st.me);
                        tokio::spawn(async move {
                            // The saves of the last run may still be on their way up.
                            let _guard = lock.lock_owned().await;
                            sink(Event::CloudSyncing { app_id, sends: false });
                            let (report, start) = crate::cloud_game::before(&conn, &target, crate::cloud::Mode::Download, None, args.cloud_anyway, &stop).await;
                            if start {
                                sink(Event::CloudReport { report, held_launch: None });
                                let _ = tx.send((app_id, install_dir, args));
                            } else {
                                hold_start(me, report, args, &stop, &sink);
                            }
                        });
                    }
                    _ => launch_now!(app_id, install_dir, args),
                }
            }
        }};
    }

    loop {
        let conn = st.conn.clone();
        tokio::select! {
            p = events.recv() => match p {
                Some(p) => {
                    st.last_rx = std::time::Instant::now();
                    match st.handle(p, sink, &apps_tx) {
                        Ok(None) => {}
                        Ok(Some(Ended::Logout(reason))) => return Ok(reason),
                        Ok(Some(Ended::Dropped)) => lost!("Steam ended the session for now"),
                        Err(e) => tracing::warn!("bad message from Steam: {e}"),
                    }
                }
                None => lost!("the server closed the connection"),
            },
            cmd = next(&mut st.again, cmds) => match cmd {
                None => {
                    st.record_active_unconnected_play();
                    return Ok("Shutting down".into());
                }
                Some(cmd) if st.refused(&cmd, sink) => st.limits.put_off(cmd),
                Some(Command::UnlockParental(pin)) => st.unlock(pin, sink),
                Some(Command::LockParental) => {
                    st.limits.lock();
                    st.limits_changed(sink);
                }
                Some(Command::ReadParental) => st.read_limits(),
                Some(Command::AskForFeature(feature)) => {
                    let (conn, me, sink) = (st.conn.clone(), st.me, sink.clone());
                    tokio::spawn(async move {
                        let result = crate::parental::ask_for_feature(&conn, me, feature).await;
                        sink(Event::FeatureAskedFor { feature, result });
                    });
                }
                Some(Command::AskForPlaytime) => {
                    let (conn, me, sink) = (st.conn.clone(), st.me, sink.clone());
                    let clock = st.limits.clock();
                    let today = st.limits.now().today(clock);
                    tokio::spawn(async move { sink(Event::PlaytimeAskedFor(crate::parental::ask_for_playtime(&conn, me, today, clock).await)) });
                }
                Some(Command::LoadFamilyActivity { family_id, language }) => {
                    let (conn, sink, country) = (st.conn.clone(), sink.clone(), st.country.clone());
                    tokio::spawn(async move {
                        let activity = crate::parental::activity(&conn, family_id, unix_now(), &country, &language).await;
                        sink(Event::FamilyActivity { family_id, activity });
                    });
                }
                Some(Command::LogOut) => {
                    st.record_active_unconnected_play();
                    let _ = conn.send(emsg::CLIENT_LOG_OFF, &CMsgClientLogOff {});
                    return Ok("Logged out".into());
                }
                Some(Command::GoOnline) => {
                    if st.link != Link::Online && !connecting {
                        st.from_offline = st.link == Link::Offline;
                        st.want_online = true;
                        retry_at = Some(tokio::time::Instant::now());
                    }
                }
                Some(Command::GoOffline) => {
                    st.want_online = false;
                    retry_at = None;
                    if st.link == Link::Online {
                        let _ = conn.send(emsg::CLIENT_LOG_OFF, &CMsgClientLogOff {});
                        let (tx, rx) = st.drop_connection(sink, true);
                        events = rx;
                        quiet_tx = Some(tx);
                    } else {
                        st.set_link(Link::Offline, sink);
                    }
                }
                Some(Command::SetPersonaState(s)) => {
                    st.persona_state = s;
                    store::update(&st.account, |a| a.persona_state = Some(s));
                    let _ = set_persona(&conn, s);
                }
                Some(Command::JoinRunningGame { app_id, friend, connect }) => {
                    if let Err(e) = launch::safe_connect_args(&connect) {
                        sink(Event::Error(e));
                    } else {
                        st.join_running(app_id, friend, &connect);
                    }
                }
                Some(Command::HandOver(errand)) => st.hand_over(errand, |app_id| storage_busy(storage, app_id), sink),
                Some(Command::NameApps(apps)) => st.name_apps(apps, sink),
                Some(Command::AttachGame { app_id, install_dir }) => {
                    st.launched_dirs.insert(app_id, install_dir);
                    let token = st.ipc.register(app_id);
                    sink(Event::GameAttached { app_id, env: st.ipc.env_value(&token) });
                }
                // Like Steam: no playing while the game's files are changing.
                Some(Command::Launch { app_id, .. } | Command::LaunchWithoutCloud { app_id, .. })
                    if st.verifying.contains_key(&app_id)
                        || st.active.as_ref().is_some_and(|(a, _)| *a == app_id)
                        || st.half_updated(app_id)
                        || storage_busy(storage, app_id) =>
                {
                    sink(Event::StoreError("This game is being updated, verified, or moved. You can play when that finishes.".into()));
                }
                Some(Command::VerifyGame { game, steam_root }) => {
                    let app_id = game.app_id;
                    if st.running.contains_key(&app_id) {
                        sink(Event::VerifyFinished { app_id, result: Err("Close the game before verifying its files.".into()) });
                    } else if st.verifying.contains_key(&app_id)
                        || st.active.as_ref().is_some_and(|(a, _)| *a == app_id)
                        || storage_busy(storage, app_id)
                    {
                        sink(Event::VerifyFinished { app_id, result: Err("This game is already being updated, verified, or moved.".into()) });
                    } else {
                        let progress = std::sync::Arc::new(local::manage::Progress::default());
                        st.verifying.insert(app_id, progress.clone());
                        // The check runs on a blocking thread; this task shows its
                        // progress on the Downloads page twice a second and then
                        // reports the result, so no progress arrives after it.
                        let (p2, sink2, tx) = (progress.clone(), sink.clone(), vf_tx.clone());
                        let result = std::sync::Arc::new(std::sync::Mutex::new(None));
                        let result2 = result.clone();
                        tokio::spawn(async move {
                            loop {
                                if let Some(report) = result2.lock().unwrap().take() {
                                    let _ = tx.send((app_id, report));
                                    break;
                                }
                                sink2(Event::Download(model::DownloadStatus {
                                    app_id,
                                    phase: model::DownloadPhase::Verifying,
                                    disk_done: p2.done_bytes.load(std::sync::atomic::Ordering::Relaxed),
                                    disk_total: p2.total_bytes.load(std::sync::atomic::Ordering::Relaxed),
                                    ..Default::default()
                                }));
                                tokio::time::sleep(Duration::from_millis(500)).await;
                            }
                        });
                        tokio::task::spawn_blocking(move || {
                            let report = local::manage::verify(&steam_root, &game, &progress);
                            *result.lock().unwrap() = Some(report);
                        });
                    }
                }
                Some(Command::CancelVerify { app_id }) => {
                    if let Some(p) = st.verifying.get(&app_id) {
                        p.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
                    }
                }
                Some(Command::Launch { app_id, install_dir, args }) => {
                    if let Err(e) = launch::safe_connect_args(&args.connect) {
                        sink(Event::Error(e));
                    } else if st.left_running(app_id) {
                        sink(Event::Error("The game is already running".into()));
                    } else {
                        // Like Steam: subscribed Workshop items are downloaded
                        // (or updated) before the game starts, then cloud saves.
                        let sync = if let Some(app) = st.apps.get(&app_id) {
                            let mode = st.game_launch_mode(app, &install_dir, args.controller);
                            // The official client asks by itself.
                            let agreements = if matches!(mode, crate::LaunchMode::OfficialSteam { .. }) { Vec::new() } else { st.agreements_left(app) };
                            if !agreements.is_empty() {
                                sink(Event::AgreementsWait { app_id, agreements, then: Box::new(Command::Launch { app_id, install_dir, args }) });
                                continue;
                            }
                            let starts_here = !matches!(mode, crate::LaunchMode::OfficialSteam { .. }) && !st.running.contains_key(&app_id);
                            if !args.entry_chosen && starts_here {
                                let entries = launch::entries_to_choose(app, &install_dir, |dlc| st.apps.contains_key(&dlc));
                                if !entries.is_empty() {
                                    sink(Event::LaunchChoice { app_id, install_dir, args, entries });
                                    continue;
                                }
                            }
                            // Only Steam knows the key.
                            if !args.key_shown && starts_here && st.link == Link::Online && app.cd_key.as_ref().is_some_and(|k| k.start) {
                                sink(Event::CdKeyFirst { app_id, install_dir, args });
                                continue;
                            }
                            if !st.running.contains_key(&app_id) && launch::needs_anti_cheat_warning(app, &install_dir, &mode) {
                                sink(Event::AntiCheatWarning { app_id, install_dir, args, skip_cloud: false });
                                continue;
                            }
                            if args.without_tools {
                                st.without_tools.insert(app_id);
                            }
                            if let Some(why) = st.waits_for_tools(app_id, &install_dir, &args, false) {
                                sink(why);
                                continue;
                            }
                            if !args.without_saves
                                && !st.running.contains_key(&app_id)
                                && let Some(from) = st.saves_elsewhere(app, &install_dir)
                            {
                                sink(Event::SavesElsewhere { app_id, install_dir, args, from });
                                continue;
                            }
                            // The official client sees to this itself.
                            if !args.copies_anyway
                                && !matches!(mode, crate::LaunchMode::OfficialSteam { .. })
                                && !st.running.contains_key(&app_id)
                                && let Some(playing) = st.no_copy_left(app_id)
                            {
                                sink(Event::SharedCopyInUse { app_id, install_dir, args, playing });
                                continue;
                            }
                            mode.uses_aurora_workshop()
                        } else {
                            false
                        };
                        if !st.running.contains_key(&app_id) {
                            sink(Event::GameLaunching { app_id });
                        }
                        let library = crate::workshop::library_of(&install_dir).filter(|_| sync && st.link == Link::Online && !st.running.contains_key(&app_id));
                        match library {
                            Some(library) => {
                                st.preparing.insert(app_id);
                                let (conn, sink, tx, me, cell, opts) = (
                                    st.conn.clone(),
                                    sink.clone(),
                                    ws_tx.clone(),
                                    st.me,
                                    st.download_cell.unwrap_or(st.cell_id),
                                    st.workshop_options(),
                                );
                                tokio::spawn(async move {
                                    let result = crate::workshop::sync(&conn, me, app_id, &library, cell, Vec::new(), opts).await;
                                    if !matches!(&result, Ok(r) if r.downloaded.is_empty() && r.failed.is_empty()) {
                                        sink(Event::WorkshopSync { app_id, result });
                                    }
                                    let _ = tx.send((app_id, install_dir, args));
                                });
                            }
                            None => launch_cloud!(app_id, install_dir, args),
                        }
                    }
                }
                Some(Command::SyncWorkshop { app_id }) => st.sync_workshop(app_id, Vec::new(), sink),
                Some(Command::InspectInputConfig { key, install_dir }) => {
                    if key.account != model::account_id(st.me) {
                        continue;
                    }
                    let root = st
                        .steam_root
                        .clone()
                        .or_else(|| launch::reg_string("Software\\Valve\\Steam", "SteamPath").map(|p| std::path::PathBuf::from(p.replace('/', "\\"))))
                        .unwrap_or_default();
                    let (conn, me, sink) = (st.conn.clone(), st.me, sink.clone());
                    tokio::spawn(async move {
                        let report = crate::input_config::inspect(&conn, key.app_id, me, &root, &install_dir).await;
                        sink(Event::InputConfigInspected { key, report });
                    });
                }
                Some(Command::QueryControllerLayouts { key, cursor }) => {
                    if key.account != model::account_id(st.me) {
                        continue;
                    }
                    let (conn, sink) = (st.conn.clone(), sink.clone());
                    let online = st.link == Link::Online;
                    tokio::spawn(async move {
                        let result = if online {
                            crate::input_config::community::query(&conn, key.app_id, cursor).await
                        } else { Err("Steam is offline".into()) };
                        sink(Event::ControllerLayouts { key, result });
                    });
                }
                Some(Command::DownloadControllerLayout { key, id }) => {
                    if key.account != model::account_id(st.me) {
                        continue;
                    }
                    let (conn, sink) = (st.conn.clone(), sink.clone());
                    let online = st.link == Link::Online;
                    tokio::spawn(async move {
                        let result = if online {
                            crate::input_config::community::download(&conn, key, id).await
                        } else { Err("Steam is offline".into()) };
                        sink(Event::ControllerLayoutDownloaded { key, result });
                    });
                }
                Some(Command::LaunchWithoutCloud { app_id, install_dir, args }) => {
                    if args.without_tools {
                        st.without_tools.insert(app_id);
                    }
                    if st.left_running(app_id) {
                        sink(Event::Error("The game is already running".into()));
                        continue;
                    }
                    if !st.running.contains_key(&app_id) {
                        sink(Event::GameLaunching { app_id });
                    }
                    let lock = cloud_lock(app_id);
                    if lock.try_lock().is_ok() {
                        launch_now!(app_id, install_dir, args);
                    } else if let Some(stop) = st.new_start(app_id) {
                        // What an upload tells Steam at its end is about the last run, not about this one.
                        let tx = launch_tx.clone();
                        tokio::spawn(async move {
                            drop(lock.lock_owned().await);
                            if !stop.load(std::sync::atomic::Ordering::Relaxed) {
                                let _ = tx.send((app_id, install_dir, args));
                            }
                        });
                    } else {
                        sink(Event::Error("Steam Cloud is already syncing this game.".into()));
                    }
                }
                Some(Command::SkipShaderCompile { app_id }) => {
                    if let Some(cancel) = st.shader_jobs.get(&app_id) {
                        cancel.store(true, std::sync::atomic::Ordering::Relaxed);
                    }
                }
                Some(Command::ProbeRegions) => {
                    let (sink, root) = (sink.clone(), st.steam_root.clone());
                    tokio::spawn(async move {
                        sink(Event::Regions(crate::regions::probe(root).await));
                    });
                }
                Some(Command::DownloadRegion { cell_id, host }) => {
                    st.download_cell = cell_id;
                    st.download_host = host;
                }
                Some(Command::CloudSettings { steam_root, disabled }) => {
                    st.steam_root = steam_root;
                    st.cloud_off = disabled.into_iter().collect();
                }
                Some(Command::CloudSync { app_id, install_dir, mode, keep, then_launch }) => {
                    if let Some(Err(e)) = then_launch.as_ref().map(|a| launch::safe_connect_args(&a.connect)) {
                        sink(Event::Error(e));
                    } else if mode != crate::cloud::Mode::Check && (st.running.contains_key(&app_id) || st.left_running(app_id)) {
                        sink(Event::Error("Close the game before syncing Steam Cloud.".into()));
                    } else if storage_busy(storage, app_id) {
                        // The page of a game looks at the cloud by itself, which is no reason for a message.
                        if mode != crate::cloud::Mode::Check {
                            sink(Event::Error("Another file operation is already in progress for this game.".into()));
                        }
                    } else if let Some(target) = st.cloud_target_any(app_id, &install_dir) {
                        let lock = cloud_lock(app_id);
                        let guard = lock.clone().try_lock_owned().ok();
                        // The answer to a question waits for its turn, a sync by hand doesn't.
                        let stop = if then_launch.is_some() { st.new_start(app_id) } else { guard.is_some().then(Default::default) };
                        let Some(stop) = stop else {
                            sink(Event::Error("Steam Cloud is already syncing this game.".into()));
                            continue;
                        };
                        if then_launch.is_some() {
                            sink(Event::GameLaunching { app_id });
                        }
                        let (conn, sink, tx, me) = (conn.clone(), sink.clone(), launch_tx.clone(), st.me);
                        tokio::spawn(async move {
                            let _guard = match guard { Some(guard) => guard, None => lock.lock_owned().await };
                            // A manual sync works even when automatic sync is off.
                            let sends = matches!(mode, crate::cloud::Mode::Upload | crate::cloud::Mode::Sync);
                            sink(Event::CloudSyncing { app_id, sends });
                            let (report, start) = match &then_launch {
                                Some(args) => crate::cloud_game::before(&conn, &target, mode, keep, args.cloud_anyway, &stop).await,
                                None if sends => (crate::cloud_game::after(&conn, &target, mode, keep).await, false),
                                None => (crate::cloud::sync(&conn, &target, mode, keep).await, false),
                            };
                            if sends && crate::cloud_game::settled(&report) && (start || then_launch.is_none()) {
                                offline::remove_cloud_pending(me, app_id);
                                sink(cloud_pending(me));
                            }
                            match then_launch {
                                Some(args) if !start => hold_start(me, report, args, &stop, &sink),
                                then_launch => {
                                    sink(Event::CloudReport { report, held_launch: None });
                                    if let Some(args) = then_launch {
                                        let _ = tx.send((app_id, install_dir, args));
                                    }
                                }
                            }
                        });
                    }
                }
                Some(Command::CloudDelete { app_id, install_dir, names }) => {
                    if st.running.contains_key(&app_id) || st.left_running(app_id) {
                        sink(Event::Error("Close the game before deleting Steam Cloud files.".into()));
                    } else if storage_busy(storage, app_id) {
                        sink(Event::Error("Another file operation is already in progress for this game.".into()));
                    } else if let Some(target) = st.cloud_target_any(app_id, &install_dir) {
                        let Ok(guard) = cloud_lock(app_id).try_lock_owned() else {
                            sink(Event::Error("Steam Cloud is already syncing this game.".into()));
                            continue;
                        };
                        sink(Event::CloudSyncing { app_id, sends: false });
                        let (conn, sink, me) = (conn.clone(), sink.clone(), st.me);
                        let by_itself = !st.cloud_off.contains(&app_id);
                        tokio::spawn(async move {
                            let _guard = guard;
                            let deleted = crate::cloud::delete(&conn, &target, &names).await;
                            let mut report = crate::cloud::sync(&conn, &target, crate::cloud::Mode::Check, None).await;
                            // A save that found no room before may fit now.
                            if by_itself && report.waiting > 0 && crate::cloud_game::settled(&report) {
                                sink(Event::CloudSyncing { app_id, sends: true });
                                report = crate::cloud_game::after(&conn, &target, crate::cloud::Mode::Upload, None).await;
                                if !crate::cloud_game::settled(&report) {
                                    offline::add_cloud_pending(me, app_id, &install_dir);
                                    sink(cloud_pending(me));
                                }
                            }
                            if let Err(e) = deleted {
                                report.errors.push((String::new(), format!("Couldn't delete from Steam Cloud: {e}")));
                            }
                            sink(Event::CloudReport { report, held_launch: None });
                        });
                    }
                }
                Some(Command::StopGame { app_id }) => st.stop_game(app_id, sink),
                Some(Command::ForgetAccount { account }) => store::remove(&account),
                Some(Command::SendMessage { to, text }) => st.send_message(to, text, sink),
                Some(Command::UpdateFriendReaction { friend, timestamp, ordinal, reaction_type, reaction, add }) => {
                    crate::chat::update_reaction(st.conn.clone(), st.me, friend, timestamp, ordinal, reaction_type, reaction, add, sink.clone());
                }
                Some(Command::LoadEmoticons) => {
                    let _ = conn.send(emsg::CLIENT_GET_EMOTICON_LIST, &CMsgClientGetEmoticonList {});
                }
                Some(Command::SendChatPicture { id, recipient, picture, spoiler }) => st.send_chat_picture(id, recipient, picture, spoiler, sink),
                Some(Command::ReportMessage { id, to, from, timestamp, ordinal, reason, text, language }) => {
                    let (conn, me, sink) = (st.conn.clone(), st.me, sink.clone());
                    tokio::spawn(async move {
                        let result = crate::chat::report(&conn, me, to, from, (timestamp, ordinal), reason, text, language).await;
                        if let Err(e) = &result {
                            tracing::warn!("report of a message: {e}");
                        }
                        sink(Event::MessageReported { id, result: result.map_err(|e| if let net::Error::EResult(code, _) = e { code } else { 0 }) });
                    });
                }
                Some(Command::FindProfile { who }) => st.with_web(sink, move |web, sink| async move {
                    let result = crate::friends_add::find(web.as_deref().ok(), &who).await;
                    sink(Event::ProfileFound { who, result });
                }),
                Some(Command::SearchPeople { text, page, language }) => st.with_web(sink, move |web, sink| async move {
                    let result = async { crate::friends_add::search(&*web?, &text, page, &language).await }.await;
                    sink(Event::PeopleFound { text, page, result });
                }),
                Some(Command::LoadFriendInvite { create }) => {
                    let (conn, me, sink) = (st.conn.clone(), st.me, sink.clone());
                    tokio::spawn(async move { sink(Event::FriendInvite(crate::friends_add::invite(&conn, me, create).await)) });
                }
                Some(Command::RedeemFriendInvite { steam_id, token }) => {
                    let (conn, sink) = (st.conn.clone(), sink.clone());
                    tokio::spawn(async move { sink(Event::FriendInviteRedeemed { steam_id, result: crate::friends_add::redeem(&conn, steam_id, &token).await }) });
                }
                Some(Command::LoadTradeOfferUrl) => {
                    let (conn, me, sink) = (st.conn.clone(), st.me, sink.clone());
                    tokio::spawn(async move { sink(Event::TradeOfferUrl(crate::chat_attachments::trade_offer_url(&conn, me).await)) });
                }
                Some(Command::LoadChatGroups) => crate::chat_groups::load_my_groups(st.conn.clone(), st.me, st.active_groups.clone(), sink.clone()),
                Some(Command::OpenChatGroup { group_id }) => crate::chat_groups::load_group_state(st.conn.clone(), st.me, group_id, st.active_groups.clone(), sink.clone()),
                Some(Command::LoadGroupHistory { group_id, chat_id, before }) => crate::chat_groups::load_history(st.conn.clone(), st.me, group_id, chat_id, before, sink.clone()),
                Some(Command::SendGroupMessage { group_id, chat_id, text }) => crate::chat_groups::send_message(st.conn.clone(), st.me, group_id, chat_id, text, sink.clone()),
                Some(Command::AckGroupMessage { group_id, chat_id, timestamp }) => crate::chat_groups::ack_message(&st.conn, group_id, chat_id, timestamp),
                Some(Command::CreateChatGroup { name, invitees }) => crate::chat_groups::create_group(st.conn.clone(), st.me, st.active_groups.clone(), name, invitees, sink.clone()),
                Some(Command::InviteToChatGroup { group_id, chat_id, friend }) => crate::chat_groups::invite_friend(st.conn.clone(), group_id, chat_id, friend, sink.clone()),
                Some(Command::JoinChatGroup { group_id, chat_id, invite_code }) => _ = crate::chat_groups::join_group(st.conn.clone(), st.me, st.active_groups.clone(), group_id, chat_id, invite_code, sink.clone()),
                Some(Command::JoinClanChat { clan }) => st.join_clan_chat(clan, sink),
                Some(Command::LeaveChatGroup { group_id }) => crate::chat_groups::leave_group(st.conn.clone(), st.active_groups.clone(), group_id, sink.clone()),
                Some(Command::SaveChatGroup { group_id, name }) => crate::chat_groups::save_group(st.conn.clone(), st.me, st.active_groups.clone(), group_id, name, sink.clone()),
                Some(Command::RenameChatGroup { group_id, name }) => crate::chat_groups::rename_group(st.conn.clone(), st.me, st.active_groups.clone(), group_id, name, sink.clone()),
                Some(Command::SetChatGroupTagline { group_id, tagline }) => crate::chat_groups::set_tagline(st.conn.clone(), st.me, st.active_groups.clone(), group_id, tagline, sink.clone()),
                Some(Command::CreateChatChannel { group_id, name, allow_voice }) => crate::chat_groups::create_channel(st.conn.clone(), st.me, st.active_groups.clone(), group_id, name, allow_voice, sink.clone()),
                Some(Command::RenameChatChannel { group_id, chat_id, name }) => crate::chat_groups::rename_channel(st.conn.clone(), st.me, st.active_groups.clone(), group_id, chat_id, name, sink.clone()),
                Some(Command::DeleteChatChannel { group_id, chat_id }) => crate::chat_groups::delete_channel(st.conn.clone(), st.me, st.active_groups.clone(), group_id, chat_id, sink.clone()),
                Some(Command::CreateGroupInviteLink { group_id, chat_id, seconds_valid }) => crate::chat_groups::create_invite_link(st.conn.clone(), group_id, chat_id, seconds_valid, sink.clone()),
                Some(Command::LoadGroupInviteLinks { group_id }) => _ = crate::chat_groups::load_invite_links(st.conn.clone(), group_id, sink.clone()),
                Some(Command::DeleteGroupInviteLink { group_id, code }) => crate::chat_groups::delete_invite_link(st.conn.clone(), group_id, code, sink.clone()),
                Some(Command::ResolveGroupInvite { invite }) => crate::chat_groups::resolve_invite(st.conn.clone(), st.me, invite, sink.clone()),
                Some(Command::KickGroupMember { group_id, steam_id, expiration_secs }) => crate::chat_groups::kick_member(st.conn.clone(), group_id, steam_id, expiration_secs, sink.clone()),
                Some(Command::BanGroupMember { group_id, steam_id, ban }) => crate::chat_groups::ban_member(st.conn.clone(), group_id, steam_id, ban, sink.clone()),
                Some(Command::LoadGroupBanList { group_id }) => crate::chat_groups::load_ban_list(st.conn.clone(), group_id, sink.clone()),
                Some(Command::LoadGroupInvited { group_id }) => crate::chat_groups::load_invited(st.conn.clone(), st.me, group_id, sink.clone()),
                Some(Command::ChangeGroup { group_id, change }) => crate::chat_groups::change_group(st.conn.clone(), st.me, st.active_groups.clone(), group_id, change, sink.clone()),
                Some(Command::SetGroupPicture { group_id, picture }) => {
                    let (conn, me, active) = (st.conn.clone(), st.me, st.active_groups.clone());
                    st.with_web(sink, move |web, sink| async move {
                        let result = async { crate::chat_groups::set_picture(&conn, &*web?, group_id, &picture).await }.await;
                        if let Err(e) = &result {
                            tracing::warn!("picture of a group chat: {e}");
                        }
                        sink(Event::GroupPictureSet { group_id, result });
                        crate::chat_groups::load_group_state(conn, me, group_id, active, sink);
                    });
                }
                Some(Command::UpdateGroupReaction { group_id, chat_id, timestamp, ordinal, reaction_type, reaction, add }) => {
                    crate::chat_groups::update_reaction(st.conn.clone(), st.me, group_id, chat_id, timestamp, ordinal, reaction_type, reaction, add, sink.clone());
                }
                Some(Command::LoadReactors { group_id, reaction, reaction_type }) => crate::chat_groups::load_reactors(st.conn.clone(), st.me, group_id, reaction, reaction_type, sink.clone()),
                Some(Command::DeleteGroupMessages { group_id, chat_id, messages }) => crate::chat_groups::delete_messages(st.conn.clone(), group_id, chat_id, messages, sink.clone()),
                Some(Command::SetGroupNotificationPrefs { group_id, unread_muted, desktop_level }) => {
                    crate::chat_groups::set_preferences(st.conn.clone(), st.me, st.active_groups.clone(), group_id, unread_muted, desktop_level, sink.clone());
                }
                Some(Command::SearchGroupMembers { group_id, query }) => crate::chat_groups::search_members(st.conn.clone(), group_id, query, sink.clone()),
                Some(Command::InviteToLobby { app_id, lobby, friend }) => {
                    // Steam's own lobby invite: it lets them in (private and
                    // friends-only lobbies) and Steam writes the [lobbyinvite]
                    // chat message every client shows.
                    crate::ipc::lobby_invite(&st.conn, app_id, lobby, friend);
                }
                Some(Command::LoadHistory { friend }) => st.load_history(friend, sink),
                Some(Command::LoadProfile { steam_id }) => st.load_profile(steam_id, sink),
                Some(Command::AddFriend { steam_id }) => {
                    let _ = conn.send(emsg::CLIENT_ADD_FRIEND, &CMsgClientAddFriend { steamid_to_add: Some(steam_id), ..Default::default() });
                }
                Some(Command::RemoveFriend { steam_id }) => {
                    let _ = conn.send(emsg::CLIENT_REMOVE_FRIEND, &CMsgClientRemoveFriend { friendid: Some(steam_id) });
                }
                Some(Command::LoadInventory { steam_id, app_id, context_id, language }) => st.load_inventory(steam_id, app_id, context_id, language, sink),
                Some(Command::LoadInventoryApps { steam_id }) => st.load_inventory_apps(steam_id, sink),
                Some(Command::MarketPrice { app_id, hash_name, currency, country, full }) => st.market_price(app_id, hash_name, currency, country, full, sink),
                Some(Command::MarketPrices { app_id, names, currency }) => st.ask_market(sink, move |web, sink| async move {
                    let found = |hash_name, price| sink(Event::MarketPrice { app_id, hash_name, result: Ok(price) });
                    let result = crate::market::price_pages(web.as_deref().ok(), app_id, &names, currency, found).await;
                    if let Err(e) = &result {
                        tracing::info!("market prices of {app_id}: {e}");
                    }
                    sink(Event::MarketPricesDone { app_id, busy: result.is_err_and(|e| e == crate::market::MARKET_BUSY) });
                }),
                Some(Command::SellItem { app_id, context_id, asset_id, amount, receive }) => st.sell_item(app_id, context_id, asset_id, amount, receive, sink),
                Some(Command::LoadMyListings) => st.my_listings(sink),
                Some(Command::LoadProfileEdit { language }) => {
                    let conn = st.conn.clone();
                    st.with_web(sink, move |web, sink| async move {
                        let r = match web {
                            Ok(w) => crate::profile_edit::load(&w, &conn, &language).await,
                            Err(e) => Err(e),
                        };
                        sink(Event::ProfileEdit(r));
                    })
                }
                Some(Command::SaveProfileInfo(e)) => st.with_web(sink, move |web, sink| async move {
                    let result = match web {
                        Ok(w) => crate::profile_edit::save_info(&w, &e).await,
                        Err(e) => Err(e),
                    };
                    sink(Event::ProfileSaved { what: model::ProfileSave::Info, result });
                }),
                Some(Command::SaveProfilePrivacy(p)) => st.with_web(sink, move |web, sink| async move {
                    let result = match web {
                        Ok(w) => crate::profile_edit::save_privacy(&w, &p).await,
                        Err(e) => Err(e),
                    };
                    sink(Event::ProfileSaved { what: model::ProfileSave::Privacy, result });
                }),
                Some(Command::UploadAvatar { path }) => st.with_web(sink, move |web, sink| async move {
                    let result = match web {
                        Ok(w) => match crate::profile_edit::read_avatar_file(&path) {
                            Ok((bytes, name)) => crate::profile_edit::upload_avatar(&w, bytes, &name).await,
                            Err(e) => Err(e),
                        },
                        Err(e) => Err(e),
                    };
                    sink(Event::ProfileSaved { what: model::ProfileSave::Avatar, result });
                }),
                Some(Command::EquipProfileItem { kind, id }) => {
                    let (conn, sink) = (st.conn.clone(), sink.clone());
                    tokio::spawn(async move {
                        let result = crate::profile_edit::equip(&conn, kind, id).await;
                        sink(Event::ProfileSaved { what: model::ProfileSave::Item, result });
                    });
                }
                Some(Command::SetBackgroundFullScreen { id, full }) => {
                    let (conn, sink) = (st.conn.clone(), sink.clone());
                    tokio::spawn(async move {
                        let result = crate::profile_edit::set_background_full(&conn, id, full).await;
                        sink(Event::ProfileSaved { what: model::ProfileSave::BackgroundFlags, result });
                    });
                }
                Some(Command::SetFavoriteBadge { badge }) => {
                    let (conn, sink) = (st.conn.clone(), sink.clone());
                    tokio::spawn(async move {
                        let result = crate::profile_edit::set_favorite_badge(&conn, badge).await;
                        sink(Event::ProfileSaved { what: model::ProfileSave::Badge, result });
                    });
                }
                Some(Command::SetProfileTheme(theme)) => {
                    let (conn, sink) = (st.conn.clone(), sink.clone());
                    tokio::spawn(async move {
                        let result = crate::profile_edit::set_theme(&conn, &theme).await;
                        sink(Event::ProfileSaved { what: model::ProfileSave::Theme, result });
                    });
                }
                Some(Command::LoadLocations { country, state }) => st.with_web(sink, move |web, sink| async move {
                    let result = crate::profile_edit::locations(web.as_deref().ok(), country.as_deref(), state.as_deref()).await;
                    sink(Event::Locations { country, state, result });
                }),
                Some(Command::LoadSteamCollections) => {
                    let (conn, sink) = (conn.clone(), sink.clone());
                    tokio::spawn(async move {
                        sink(Event::SteamCollections(crate::collections::load(&conn).await));
                    });
                }
                Some(Command::SaveSteamCollections { save, delete }) => {
                    let (conn, sink) = (conn.clone(), sink.clone());
                    tokio::spawn(async move {
                        let result = crate::collections::save(&conn, &save, &delete).await;
                        if let Err(e) = &result {
                            tracing::warn!("saving collections to Steam failed: {e}");
                        }
                        sink(Event::SteamCollectionsSaved { save, delete, result });
                    });
                }
                Some(Command::LoadPlayNext { ignore }) => {
                    let (conn, sink) = (conn.clone(), sink.clone());
                    tokio::spawn(async move {
                        let req = proto::CPlayerGetPlayNextRequest { ignore_appids: ignore, ..Default::default() };
                        let answer = conn.call::<_, proto::CPlayerGetPlayNextResponse>("Player.GetPlayNext#1", &req).await;
                        sink(Event::PlayNext(answer.map(|r| r.appids).map_err(|e| e.to_string())));
                    });
                }
                Some(Command::LoadComments { steam_id, start }) => st.with_web(sink, move |web, sink| async move {
                    let result = crate::social::comments(web.as_deref().ok(), steam_id, start).await;
                    sink(Event::Comments { steam_id, result });
                }),
                Some(Command::LoadProfilePage { steam_id, language }) => st.with_web(sink, move |web, sink| async move {
                    let result = crate::profile_page::load(web.as_deref().ok(), steam_id, &language).await;
                    sink(Event::ProfilePage { steam_id, result });
                }),
                Some(Command::LoadAliases { steam_id }) => st.with_web(sink, move |web, sink| async move {
                    let result = crate::social::aliases(web.as_deref().ok(), steam_id).await;
                    sink(Event::Aliases { steam_id, result });
                }),
                Some(Command::ResolveProfileUrl { vanity }) => st.with_web(sink, move |web, sink| async move {
                    let vanity = vanity.to_ascii_lowercase();
                    let result = crate::social::resolve_vanity(web.as_deref().ok(), &vanity).await;
                    sink(Event::ProfileUrlResolved { vanity, result });
                }),
                Some(Command::ClearAliases) => {
                    let me = st.me;
                    st.with_web(sink, move |web, sink| async move {
                        let result = match web {
                            Ok(w) => crate::social::clear_aliases(&w, me).await,
                            Err(e) => Err(e),
                        };
                        sink(Event::AliasesCleared(result));
                    })
                }
                Some(Command::LoadShowcases { steam_id, language }) => {
                    let (conn, sink) = (st.conn.clone(), sink.clone());
                    tokio::spawn(async move {
                        let result = crate::showcases::load(&conn, steam_id, &language).await;
                        sink(Event::Showcases { steam_id, result });
                    });
                }
                Some(Command::SetNickname { steam_id, nickname }) => {
                    let nick = nickname.clone().unwrap_or_default();
                    let _ = st.conn.send(emsg::AM_CLIENT_SET_PLAYER_NICKNAME, &CMsgClientSetPlayerNickname { steamid: Some(steam_id), nickname: Some(nick) });
                    match nickname.filter(|n| !n.is_empty()) {
                        Some(n) => st.nicknames.insert(steam_id, n),
                        None => st.nicknames.remove(&steam_id),
                    };
                    let entry = st.personas.entry(steam_id).or_insert_with(|| Persona { steam_id, ..Default::default() });
                    entry.nickname = st.nicknames.get(&steam_id).cloned();
                    sink(Event::Personas(vec![entry.clone()]));
                }
                Some(Command::CreateFriendCategory { name, friends }) => {
                    let (conn, sink, me) = (st.conn.clone(), sink.clone(), st.me);
                    tokio::spawn(async move { sink(crate::friend_categories::create(&conn, me, name, friends).await) });
                }
                Some(Command::EditFriendCategory { id, name, add, remove }) => {
                    let (conn, sink) = (st.conn.clone(), sink.clone());
                    tokio::spawn(async move { sink(crate::friend_categories::edit(&conn, id, name, add, remove).await) });
                }
                Some(Command::DeleteFriendCategory { id }) => {
                    let (conn, sink, me) = (st.conn.clone(), sink.clone(), st.me);
                    tokio::spawn(async move { sink(crate::friend_categories::delete(&conn, me, id).await) });
                }
                Some(Command::BlockFriend { steam_id, block }) => st.with_web(sink, move |web, sink| async move {
                    let result = match web {
                        Ok(w) => crate::social::block_user(&w, steam_id, block).await,
                        Err(e) => Err(e),
                    };
                    sink(Event::Blocked { steam_id, result });
                }),
                Some(Command::QueryServer { addr }) => {
                    let sink = sink.clone();
                    tokio::task::spawn_blocking(move || {
                        let result = crate::a2s::query(&addr);
                        sink(Event::ServerInfo { addr, result });
                    });
                }
                Some(Command::BrowseGameServers { request_id, filter, max }) => {
                    let conn = st.conn.clone();
                    let sink = sink.clone();
                    let app_id = filter
                        .split('\\')
                        .collect::<Vec<_>>()
                        .windows(2)
                        .find(|w| w[0].eq_ignore_ascii_case("appid"))
                        .and_then(|w| w[1].parse::<AppId>().ok())
                        .unwrap_or(0);
                    tokio::spawn(async move {
                        let result = crate::game_servers::browse(&conn, app_id, &filter, max)
                            .await
                            .map(|list| list.into_iter().map(crate::game_servers::entry_from_wire).collect());
                        sink(Event::GameServerList { request_id, result });
                    });
                }
                Some(Command::DiscoverLanServers { request_id }) => {
                    let sink = sink.clone();
                    tokio::task::spawn_blocking(move || {
                        let found = crate::a2s::discover_lan(Duration::from_millis(1500));
                        let servers = found
                            .into_iter()
                            .map(|(addr, info)| {
                                let port = addr
                                    .rsplit_once(':')
                                    .and_then(|(_, p)| p.parse::<u16>().ok())
                                    .unwrap_or(27015);
                                let ip = local::servers::parse_ipv4_port(&addr).map(|(ip, _)| ip).unwrap_or(0);
                                model::GameServerEntry {
                                    addr,
                                    ip,
                                    game_port: port,
                                    query_port: port,
                                    steam_id: 0,
                                    app_id: 0,
                                    name: info.name,
                                    map: info.map,
                                    game_dir: String::new(),
                                    description: info.game,
                                    players: u32::from(info.players),
                                    max_players: u32::from(info.max_players),
                                    bots: u32::from(info.bots),
                                    password: info.password,
                                    secure: info.vac,
                                    ping_ms: info.ping_ms,
                                    tags: String::new(),
                                }
                            })
                            .collect();
                        sink(Event::LanServerList { request_id, servers });
                    });
                }
                Some(Command::QueryServerDetails { addr }) => {
                    let sink = sink.clone();
                    tokio::task::spawn_blocking(move || {
                        let info = crate::a2s::query(&addr);
                        sink(Event::ServerInfo { addr: addr.clone(), result: info });
                        let players = crate::a2s::query_players(&addr);
                        sink(Event::ServerPlayers { addr: addr.clone(), result: players });
                        let rules = crate::a2s::query_rules(&addr);
                        sink(Event::ServerRules { addr, result: rules });
                    });
                }
                Some(Command::LoadRecentPlayers) => {
                    let me = st.me;
                    st.with_web(sink, move |web, sink| async move {
                        let result = crate::social::recent_players(web.as_deref().ok(), me).await;
                        sink(Event::RecentPlayers(result));
                    });
                }
                Some(Command::PostComment { steam_id, text }) => st.with_web(sink, move |web, sink| async move {
                    let result = match &web {
                        Ok(w) => crate::social::post_comment(w, steam_id, &text).await,
                        Err(e) => Err(e.clone()),
                    };
                    let ok = result.is_ok();
                    sink(Event::CommentPosted { steam_id, result: result.map(|_| ()) });
                    if ok {
                        // Signed in: a profile for friends only shows nobody else its comments.
                        sink(Event::Comments { steam_id, result: crate::social::comments(web.as_deref().ok(), steam_id, 0).await });
                    }
                }),
                Some(Command::DeleteComment { steam_id, comment_id }) => {
                    let conn = st.conn.clone();
                    st.with_web(sink, move |web, sink| async move {
                    // Steam's comment service first (what its web pages use
                    // now), the old form endpoint if that fails.
                    let result = match crate::social::delete_comment_service(&conn, steam_id, comment_id).await {
                        // It is gone, even if the others can't be read again.
                        Ok(()) => Ok(crate::social::comments(web.as_deref().ok(), steam_id, 0).await),
                        Err(service) => {
                            tracing::warn!("Community.DeleteCommentFromThread: {service}");
                            match web {
                                Ok(w) => crate::social::delete_comment(&w, steam_id, comment_id).await.map(Ok),
                                Err(e) => Err(e),
                            }
                        }
                    };
                    match result {
                        Ok(result) => sink(Event::Comments { steam_id, result }),
                        Err(e) => sink(Event::Error(format!("Couldn't delete the comment: {e}"))),
                    }
                    });
                }
                Some(Command::Voice(op)) => st.voice.op(op),
                Some(Command::OpenWebPage(page)) => {
                    let (window, waits, closed) = (st.web_window.clone(), sink.clone(), st.limits.closed());
                    // A new sign-in can take a while, and nothing shows it until then.
                    let waits = tokio::spawn(async move {
                        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
                        waits(Event::WebPageWaits);
                    });
                    st.with_web(sink, move |web, sink| async move {
                        waits.abort();
                        if let Err(e) = web.and_then(|web| window.open(&web, closed, &page, &sink)) {
                            tracing::info!("web window: {e}");
                            sink(Event::WebPageFailed(page.url));
                        }
                    });
                }
                Some(Command::OpenWebView { door, page }) => {
                    let (views, closed) = (st.web_views.clone(), st.limits.closed());
                    st.with_web(sink, move |web, sink| async move {
                        match web {
                            Ok(web) => views.open(&web, closed, &door, &page, &sink),
                            Err(e) => door.fail(e),
                        }
                    });
                }
                Some(Command::LoadBadges { steam_id, language, order, page }) => st.with_web(sink, move |web, sink| async move {
                    let result = crate::social::badges(web.as_deref().ok(), steam_id, &language, order, page).await;
                    sink(Event::Badges { steam_id, order, page, result });
                }),
                Some(Command::LoadReviews { steam_id, page }) => st.with_web(sink, move |web, sink| async move {
                    let result = crate::social::reviews(web.as_deref().ok(), steam_id, page).await;
                    sink(Event::Reviews { steam_id, page, result });
                }),
                Some(Command::LoadGroups { steam_id }) => st.with_web(sink, move |web, sink| async move {
                    let result = crate::social::groups(web.as_deref().ok(), steam_id).await;
                    sink(Event::Groups { steam_id, result });
                }),
                Some(Command::LoadAppReviews { app_id, language, cursor, filter }) => {
                    let sink = sink.clone();
                    tokio::spawn(async move {
                        let more = cursor.is_some();
                        let result = crate::reviews::load_filtered(app_id, &language, cursor.as_deref().unwrap_or("*"), filter).await;
                        sink(Event::AppReviews { app_id, filter, more, result });
                    });
                }
                Some(Command::LoadMyReview { app_id }) => st.with_web(sink, move |web, sink| async move {
                    let result = match web {
                        Ok(w) => crate::reviews::mine(&w, app_id).await,
                        Err(e) => Err(e),
                    };
                    sink(Event::MyReview { app_id, result });
                }),
                Some(Command::PostReview { app_id, text, recommended, public, allow_comments, language }) => st.with_web(sink, move |web, sink| async move {
                    let draft = crate::reviews::Draft { text, recommended, public, allow_comments, language };
                    let result = match &web {
                        Ok(w) => crate::reviews::post(w, app_id, &draft).await,
                        Err(e) => Err(e.clone()),
                    };
                    let ok = result.is_ok();
                    sink(Event::ReviewSaved { app_id, deleted: false, result });
                    if let (true, Ok(w)) = (ok, web) {
                        sink(Event::MyReview { app_id, result: crate::reviews::mine(&w, app_id).await });
                    }
                }),
                Some(Command::DeleteReview { app_id }) => st.with_web(sink, move |web, sink| async move {
                    let result = match &web {
                        Ok(w) => crate::reviews::delete(w, app_id).await,
                        Err(e) => Err(e.clone()),
                    };
                    let ok = result.is_ok();
                    sink(Event::ReviewSaved { app_id, deleted: true, result });
                    if ok {
                        sink(Event::MyReview { app_id, result: Ok(None) });
                    }
                }),
                Some(Command::LoadFriendReviews { app_id }) => {
                    let (conn, sink, steam_id) = (conn.clone(), sink.clone(), st.me);
                    tokio::spawn(async move { sink(Event::FriendReviews { steam_id, app_id, result: crate::reviews::friends(&conn, app_id).await }) });
                }
                Some(Command::VoteReview { review, vote }) => st.with_web(sink, move |web, sink| async move {
                    let result = match web {
                        Ok(w) => crate::reviews::vote(&w, review, vote).await,
                        Err(e) => Err(e),
                    };
                    sink(Event::ReviewVoted { review, vote, result });
                }),
                Some(Command::LoadStoreRecommendations { language }) => {
                    let (conn, sink) = (conn.clone(), sink.clone());
                    tokio::spawn(async move {
                        sink(Event::StoreRecommendations(crate::store_recs::load(&conn, &language).await));
                    });
                }
                Some(Command::SendTradeOffer { partner, token, message, give, take }) => st.with_web(sink, move |web, sink| async move {
                    let result = match web {
                        Ok(w) => crate::market::send_trade_offer(&w, partner, token.as_deref(), &message, &give, &take).await,
                        Err(e) => Err(e),
                    };
                    sink(Event::TradeOfferSent { partner, result });
                }),
                Some(Command::LoadCardSet { steam_id, app_id, foil, language }) => st.with_web(sink, move |web, sink| async move {
                    let result = crate::social::card_set(web.as_deref().ok(), steam_id, app_id, foil, &language).await;
                    sink(Event::CardSet { steam_id, app_id, foil, result });
                }),
                Some(Command::CraftBadge { app_id, foil, craft }) => st.with_web(sink, move |web, sink| async move {
                    let result = match web {
                        Ok(web) => crate::once::craft(&web, app_id, foil, &craft).await,
                        // Without a sign-in nothing was sent.
                        Err(_) => Err(crate::once::Miss::Nothing),
                    };
                    if let Err(e) = &result {
                        tracing::warn!("craft the badge of {app_id}: {e:?}");
                    }
                    sink(Event::BadgeCrafted { app_id, foil, result });
                }),
                Some(Command::LoadNotifications) => st.load_notifications(sink),
                Some(Command::MarkNotificationsRead { ids }) => st.mark_read(ids, sink),
                Some(Command::SetNotifyPrefs(prefs)) => st.load_notify_prefs(Some(prefs), sink),
                Some(Command::LoadEmailOptOut) => st.load_email_opt_out(None, sink),
                Some(Command::SetEmailOptOut(out)) => st.load_email_opt_out(Some(out), sink),
                Some(Command::LoadSupportTickets) => st.support_tickets(sink),
                Some(Command::LoadAccountSecurity) => {
                    let (conn, sink) = (st.conn.clone(), sink.clone());
                    tokio::spawn(async move { sink(Event::AccountSecurity(crate::account::security(&conn).await)) });
                }
                Some(Command::LoadDevices) => {
                    let (conn, sink) = (st.conn.clone(), sink.clone());
                    tokio::spawn(async move { sink(Event::Devices(crate::devices::list(&conn).await)) });
                }
                Some(Command::LoadAgreement { url, language }) => {
                    let sink = sink.clone();
                    tokio::spawn(async move {
                        let result = crate::agreements::text(&url, &language).await;
                        sink(Event::AgreementText { url, language, result });
                    });
                }
                Some(Command::AcceptAgreement { id, version }) => crate::agreements::accept(st.me, id, version),
                Some(Command::LoadCdKey { app_id, key }) => st.load_cd_key(app_id, &key, sink),
                Some(Command::WatchBroadcast(who)) => {
                    st.broadcast.abort_all();
                    if let Some(steam_id) = who {
                        let (conn, sink, me, refresh, cache) = (st.conn.clone(), sink.clone(), st.me, st.refresh_token.clone(), st.web.clone());
                        st.broadcast.spawn(async move {
                            // A public one can be watched without the sign-in.
                            let web = crate::market::web(&conn, me, &refresh, &cache).await.unwrap_or_else(|_| std::sync::Arc::new(crate::market::Web::anonymous()));
                            crate::broadcast::watch(&web, steam_id, |answer| sink(Event::Broadcast { steam_id, answer })).await;
                        });
                    }
                }
                Some(Command::SignOutDevice { id }) => {
                    let (conn, sink) = (st.conn.clone(), sink.clone());
                    tokio::spawn(async move { sink(Event::DeviceSignedOut { id, result: crate::devices::sign_out(&conn, id).await }) });
                }
                Some(Command::LoadRemotePcs) if st.link == Link::Online => st.remote_pcs.look(&st.conn, sink),
                Some(Command::LoadRemotePcs) => {}
                Some(Command::AskRemotePc { pc, ask }) => st.remote_pcs.ask(&st.conn, sink, pc, ask),
                Some(Command::LoadFamily { language }) => {
                    let (conn, sink, me, family_gate) = (st.conn.clone(), sink.clone(), st.me, family_gate.clone());
                    tokio::spawn(async move { reload_family(&family_gate, &conn, &sink, me, &language).await });
                }
                Some(Command::CreateFamily { name, language }) => {
                    let (conn, sink, me, family_gate) = (st.conn.clone(), sink.clone(), st.me, family_gate.clone());
                    tokio::spawn(async move {
                        match crate::account::create_family(&conn, me, &name).await {
                            Ok(_) => {
                                sink(Event::FamilyAction(Ok(model::FamilyActionDone::Created)));
                                reload_family(&family_gate, &conn, &sink, me, &language).await;
                            }
                            Err(e) => sink(Event::FamilyAction(Err(e))),
                        }
                    });
                }
                Some(Command::RenameFamily { family_id, name, language }) => {
                    let (conn, sink, me, family_gate) = (st.conn.clone(), sink.clone(), st.me, family_gate.clone());
                    tokio::spawn(async move {
                        match crate::account::rename_family(&conn, family_id, &name).await {
                            Ok(()) => {
                                sink(Event::FamilyAction(Ok(model::FamilyActionDone::Renamed)));
                                reload_family(&family_gate, &conn, &sink, me, &language).await;
                            }
                            Err(e) => sink(Event::FamilyAction(Err(e))),
                        }
                    });
                }
                Some(Command::InviteToFamily { family_id, steam_id, role, language }) => {
                    let (conn, sink, me, family_gate) = (st.conn.clone(), sink.clone(), st.me, family_gate.clone());
                    tokio::spawn(async move {
                        match crate::account::invite_to_family(&conn, family_id, steam_id, role).await {
                            Ok(needs_2fa) => {
                                sink(Event::FamilyAction(Ok(model::FamilyActionDone::Invited { needs_2fa })));
                                reload_family(&family_gate, &conn, &sink, me, &language).await;
                            }
                            Err(e) => sink(Event::FamilyAction(Err(e))),
                        }
                    });
                }
                Some(Command::CancelFamilyInvite { family_id, steam_id, language }) => {
                    let (conn, sink, me, family_gate) = (st.conn.clone(), sink.clone(), st.me, family_gate.clone());
                    tokio::spawn(async move {
                        match crate::account::cancel_family_invite(&conn, family_id, steam_id).await {
                            Ok(()) => {
                                sink(Event::FamilyAction(Ok(model::FamilyActionDone::InviteCancelled)));
                                reload_family(&family_gate, &conn, &sink, me, &language).await;
                            }
                            Err(e) => sink(Event::FamilyAction(Err(e))),
                        }
                    });
                }
                Some(Command::ResendFamilyInvite { family_id, steam_id }) => {
                    let (conn, sink) = (st.conn.clone(), sink.clone());
                    tokio::spawn(async move {
                        match crate::account::resend_family_invite(&conn, family_id, steam_id).await {
                            Ok(()) => sink(Event::FamilyAction(Ok(model::FamilyActionDone::InviteResent))),
                            Err(e) => sink(Event::FamilyAction(Err(e))),
                        }
                    });
                }
                Some(Command::JoinFamily { family_id, language }) => {
                    let (conn, sink, me, family_gate) = (st.conn.clone(), sink.clone(), st.me, family_gate.clone());
                    tokio::spawn(async move {
                        match crate::account::join_family(&conn, family_id).await {
                            Ok(outcome) => {
                                sink(Event::FamilyAction(Ok(model::FamilyActionDone::Joined(outcome))));
                                reload_family(&family_gate, &conn, &sink, me, &language).await;
                            }
                            Err(e) => sink(Event::FamilyAction(Err(e))),
                        }
                    });
                }
                Some(Command::ConfirmJoinFamily { family_id, invite_id, code, language }) => {
                    let (conn, sink, me, family_gate) = (st.conn.clone(), sink.clone(), st.me, family_gate.clone());
                    tokio::spawn(async move {
                        match crate::account::confirm_join_family(&conn, family_id, invite_id, code).await {
                            Ok(()) => {
                                sink(Event::FamilyAction(Ok(model::FamilyActionDone::Joined(model::FamilyOutcome::Done))));
                                reload_family(&family_gate, &conn, &sink, me, &language).await;
                            }
                            Err(e) => sink(Event::FamilyAction(Err(e))),
                        }
                    });
                }
                Some(Command::RemoveFromFamily { family_id, steam_id, language }) => {
                    let (conn, sink, me, family_gate) = (st.conn.clone(), sink.clone(), st.me, family_gate.clone());
                    tokio::spawn(async move {
                        match crate::account::remove_from_family(&conn, family_id, steam_id).await {
                            Ok(()) => {
                                let done = if steam_id == me { model::FamilyActionDone::Left } else { model::FamilyActionDone::Removed };
                                sink(Event::FamilyAction(Ok(done)));
                                reload_family(&family_gate, &conn, &sink, me, &language).await;
                            }
                            Err(e) => sink(Event::FamilyAction(Err(e))),
                        }
                    });
                }
                Some(Command::DeleteFamily { family_id, language }) => {
                    let (conn, sink, me, family_gate) = (st.conn.clone(), sink.clone(), st.me, family_gate.clone());
                    tokio::spawn(async move {
                        match crate::account::delete_family(&conn, family_id).await {
                            Ok(()) => {
                                sink(Event::FamilyAction(Ok(model::FamilyActionDone::Deleted)));
                                reload_family(&family_gate, &conn, &sink, me, &language).await;
                            }
                            Err(e) => sink(Event::FamilyAction(Err(e))),
                        }
                    });
                }
                Some(Command::SetPreferredLender { request_id, family_id, app_id, lender }) => {
                    let (conn, sink, steam_id, family_gate) = (st.conn.clone(), sink.clone(), st.me, family_gate.clone());
                    tokio::spawn(async move {
                        let _guard = family_gate.loading.lock().await;
                        let result = crate::account::set_preferred_lender(&conn, family_id, app_id, lender).await;
                        sink(Event::PreferredCopyChanged { request_id, steam_id, family_id, app_id, lender, result });
                    });
                }
                Some(Command::LoadPurchases { language, cursor }) => st.with_web(sink, move |web, sink| async move {
                    let more = cursor.is_some();
                    let result = match web {
                        Ok(w) => crate::account::purchases(&w, &language, cursor).await,
                        Err(e) => Err(e),
                    };
                    sink(Event::Purchases { more, result });
                }),
                Some(Command::LoadLicenses { language }) => st.with_web(sink, move |web, sink| async move {
                    let result = match web {
                        Ok(w) => crate::account::licenses(&w, &language).await,
                        Err(e) => Err(e),
                    };
                    sink(Event::LicenseList(result));
                }),
                Some(Command::LoadSupportTicket { id, url }) => st.support_ticket(id, url, sink),
                Some(Command::CancelListing { listing_id }) => st.cancel_listing(listing_id, sink),
                Some(Command::CancelBuyOrder { order_id }) => st.cancel_buy_order(order_id, sink),
                Some(Command::LoadPlayerGames { steam_id, language }) => st.load_player_games(steam_id, language, sink),
                Some(Command::LoadFriendApps { steam_id }) => {
                    let (conn, sink) = (st.conn.clone(), sink.clone());
                    tokio::spawn(async move {
                        // What the Steam client asks for when a friend is in a filter.
                        let req = CPlayerGetOwnedGamesRequest { steamid: Some(steam_id), include_all_free_games: Some(true), skip_unvetted_apps: Some(false), ..Default::default() };
                        let result = owned_games(&conn, &req).await.map(|games| games.iter().map(|g| g.appid() as AppId).collect());
                        sink(Event::FriendApps { steam_id, result });
                    });
                }
                Some(Command::LoadAchievementProgress { app_ids }) => st.load_achievement_progress(app_ids, sink),
                Some(Command::LoadAchievements { app_id, language }) => st.load_achievements(app_id, language, None, sink),
                Some(Command::LoadGamePage { app_id, language }) => st.load_game_page(app_id, language, sink),
                Some(Command::LoadFriendsOfGame { app_id }) => st.load_friends_of_game(app_id, sink),
                Some(Command::LoadGameActivity { app_id, language, before }) => {
                    let (conn, sink, me, pages) = (conn.clone(), sink.clone(), st.me, st.pages.clone());
                    tokio::spawn(async move { pages.older_activity(&conn, me, app_id, &language, before, &sink).await });
                }
                Some(Command::CheckAchievementUnlocks { app_id, language, since, seen }) => {
                    if st.link == Link::Online && st.running.contains_key(&app_id) {
                        st.load_achievements(app_id, language, Some((since, seen)), sink);
                    }
                }
                Some(Command::ActivateKey { key }) => st.activate_key(key, sink),
                Some(Command::Install(req)) => {
                    if storage_busy(storage, req.app_id) || crate::tools::changing(req.app_id) == Some(crate::tools::UNINSTALLING) {
                        sink(Event::DownloadFinished { app_id: req.app_id, result: Err("Wait for the file operation to finish before updating this game.".into()) });
                    } else if st.left_to_steam(req.app_id) {
                        // An update by itself needs no answer.
                        if !req.auto {
                            sink(Event::DownloadFinished { app_id: req.app_id, result: Err("The official Steam client was asked to install this game. Let it finish there first.".into()) });
                        }
                    } else if !req.auto
                        && !crate::download::recorded(&req)
                        && let Some(agreements) = st.apps.get(&req.app_id).map(|app| st.agreements_left(app)).filter(|a| !a.is_empty())
                    {
                        sink(Event::AgreementsWait { app_id: req.app_id, agreements, then: Box::new(Command::Install(req)) });
                    } else {
                        st.add_download(req);
                        st.pump(sink, &dl_tx);
                        st.save_downloads();
                    }
                }
                Some(Command::PauseDownload { app_id }) => {
                    st.auto_paused = false;
                    st.with_progress(app_id, |p| p.paused.store(true, std::sync::atomic::Ordering::Relaxed));
                }
                Some(Command::ResumeDownload { app_id }) => {
                    st.with_progress(app_id, |p| p.paused.store(false, std::sync::atomic::Ordering::Relaxed));
                    if st.held && st.active.as_ref().is_some_and(|a| a.0 == app_id) {
                        st.hold_downloads(false, sink);
                    }
                }
                Some(Command::HoldDownloads(on)) => {
                    st.hold_downloads(on, sink);
                    st.pump(sink, &dl_tx);
                }
                Some(Command::StartDownload { app_id }) => {
                    if st.start_download(app_id, sink) {
                        st.pump(sink, &dl_tx);
                    }
                    st.save_downloads();
                }
                Some(Command::LookAtLeftGames) => st.look_at_left_games(&closed_tx),
                Some(Command::ClearDownloads(ids)) => {
                    st.take_off(&ids);
                    sink(Event::DownloadsCleared(ids));
                }
                Some(Command::SetAutoDownloads(on)) => {
                    st.auto_downloads = on;
                    // Turned back on: pick up anything saved and get it going
                    // (restore_downloads skips anything already in flight).
                    if on {
                        st.restore_downloads(sink, &dl_tx);
                    }
                    st.pump(sink, &dl_tx);
                }
                Some(Command::UpdateRules(rules)) => {
                    st.update_rules = rules;
                    st.keep_update_hours(local_hour(), sink, &dl_tx);
                    st.tell_queue(sink);
                }
                Some(Command::CancelDownload { app_id }) => st.cancel_download(app_id, sink),
                Some(Command::RemoveTool { tool }) => st.remove_tool(tool, sink),
                Some(Command::ReorderDownloads { order, moved }) => {
                    st.reorder_downloads(&order, moved);
                    st.pump(sink, &dl_tx);
                    st.save_downloads();
                }
                Some(Command::DownloadLimits { limit_kbps, concurrency }) => {
                    st.limit_kbps = limit_kbps;
                    st.concurrency = concurrency.clamp(1, 64);
                    if let Some((_, p)) = &st.active {
                        p.limit_kbps.store(limit_kbps, std::sync::atomic::Ordering::Relaxed);
                    }
                }
                Some(Command::WorkshopQuery { request_id, app_id, query_type, page, search, days, tags }) => {
                    st.workshop_query(request_id, app_id, query_type, page, search, days, tags, sink)
                }
                Some(Command::WorkshopSubscribe { app_id, file_id }) => st.workshop_subscribe(app_id, file_id, sink),
                Some(Command::WorkshopChange { app_id, change }) => st.workshop_change(app_id, change, sink),
                Some(Command::LoadSubscriptions { app_id, language }) => {
                    let (conn, me, sink, root) = (st.conn.clone(), st.me, sink.clone(), list_root(&st.steam_root));
                    tokio::spawn(async move {
                        let result = crate::workshop::list(&conn, me, app_id, &language).await;
                        if let Ok(list) = &result {
                            crate::game_ugc::refresh_list(&root, app_id, me, list.iter().map(|s| (s.entry.id, s.since)).collect()).await;
                        }
                        sink(Event::Subscriptions { app_id, result });
                    });
                }
                Some(Command::SubscriptionsSaved { app_id }) => st.ipc.push(app_id, GameEvent::SubscriptionsChanged),
                Some(Command::LoadWorkshopTags { app_id, language }) => {
                    let sink = sink.clone();
                    tokio::spawn(async move {
                        let result = crate::social::workshop_tags(app_id, &language).await;
                        sink(Event::WorkshopTags { app_id, result });
                    });
                }
                Some(Command::LoadWishlist) => st.load_wishlist(sink),
                Some(Command::LoadUserWishlist { steam_id }) => st.load_user_wishlist(steam_id, sink),
                Some(Command::WishlistAdd { app_id }) => st.wishlist_change(app_id, true, sink),
                Some(Command::WishlistRemove { app_id }) => st.wishlist_change(app_id, false, sink),
                Some(Command::WishlistMove { app_id, to }) => st.wishlist_move(app_id, to, sink),
                Some(Command::LoadDiscoveryQueue { country, rebuild }) => st.load_discovery_queue(country, rebuild, sink),
                Some(Command::LoadPointsBalance) => {
                    let conn = conn.clone();
                    let refresh = st.refresh_token.clone();
                    let me = st.me;
                    let sink = sink.clone();
                    tokio::spawn(async move {
                        let res = fetch_points_balance(&conn, &refresh, me).await;
                        sink(Event::PointsBalance(res));
                    });
                }
                Some(Command::LoadOwnedItems { apps }) => {
                    let (conn, sink) = (conn.clone(), sink.clone());
                    tokio::spawn(async move {
                        let result = crate::once::owned(&conn, &apps).await.inspect_err(|e| tracing::warn!("community items: {e}"));
                        sink(Event::OwnedItems { apps, result });
                    });
                }
                Some(Command::LoadRewardApps) => {
                    let (conn, sink) = (conn.clone(), sink.clone());
                    tokio::spawn(async move { sink(Event::RewardApps(crate::once::reward_apps(&conn).await)) });
                }
                Some(Command::BuyReward(order)) => {
                    let (conn, sink, refresh, me) = (conn.clone(), sink.clone(), st.refresh_token.clone(), st.me);
                    tokio::spawn(async move {
                        let (result, has) = crate::once::buy(&conn, &order).await;
                        if let Err(e) = &result {
                            tracing::warn!("buy item {} of the Points Shop: {e:?}", order.defid);
                        }
                        sink(Event::PointsBalance(fetch_points_balance(&conn, &refresh, me).await));
                        sink(Event::OwnedItems { apps: order.gives.iter().map(|g| g.0).collect(), result: has });
                        sink(Event::RewardBought { defid: order.defid, result });
                    });
                }
                Some(Command::LoadGift { language }) => {
                    let (conn, sink) = (conn.clone(), sink.clone());
                    tokio::spawn(async move {
                        let result = crate::once::gift(&conn, &language).await.map_err(|_| crate::once::Miss::Unknown);
                        sink(Event::Gift { taken: false, result });
                    });
                }
                Some(Command::TakeGift { language }) => {
                    let (conn, sink) = (conn.clone(), sink.clone());
                    tokio::spawn(async move {
                        let result = crate::once::take_gift(&conn, &language).await.inspect_err(|e| tracing::warn!("free item: {e:?}"));
                        if let Some(app) = result.as_ref().ok().and_then(|g| g.item.as_ref()).map(|i| i.app_id) {
                            sink(Event::OwnedItems { apps: vec![app], result: crate::once::owned(&conn, &[app]).await });
                        }
                        sink(Event::Gift { taken: true, result });
                    });
                }
                Some(Command::EquipReward { class, app_id, id }) => {
                    let (conn, sink) = (conn.clone(), sink.clone());
                    tokio::spawn(async move {
                        let result = crate::once::equip(&conn, class, app_id, id).await.inspect_err(|e| tracing::warn!("equip item {id}: {e}"));
                        sink(Event::RewardEquipped { id, result });
                    });
                }
                Some(Command::GiveUpGame { app_id }) => {
                    let (conn, sink, gone) = (conn.clone(), sink.clone(), st.gone.clone());
                    tokio::spawn(async move {
                        let result = crate::once::give_up(&conn, app_id).await.inspect_err(|e| tracing::warn!("give up {app_id}: {e:?}"));
                        if result.is_ok() {
                            gone.lock().unwrap().insert(app_id);
                        }
                        sink(Event::GameGivenUp { app_id, result });
                    });
                }
                Some(Command::SkipDiscoveryQueueItem { app_id }) => {
                    let conn = conn.clone();
                    tokio::spawn(async move {
                        if let Err(e) = crate::discovery::skip(&conn, app_id).await {
                            tracing::warn!("discovery skip {app_id}: {e}");
                        }
                    });
                }
                Some(Command::IgnoreApp { app_id, ignore }) => st.with_web(sink, move |web, sink| async move {
                    let result = match web {
                        Ok(w) => crate::discovery::ignore(&w, app_id, ignore).await,
                        Err(e) => Err(e),
                    };
                    if let Err(e) = &result {
                        tracing::warn!("ignore app {app_id}: {e}");
                        sink(Event::StoreError(e.clone()));
                    }
                    sink(Event::AppIgnored { app_id, ignored: ignore, result });
                }),
                Some(Command::SetAppsPrivate { app_ids, private }) => st.load_private_apps(Some((app_ids, private)), sink),
                Some(Command::FollowApp { app_id, follow }) => st.with_web(sink, move |web, sink| async move {
                    let result = match web {
                        Ok(w) => crate::discovery::follow(&w, app_id, follow).await,
                        Err(e) => Err(e),
                    };
                    if let Err(e) = &result {
                        tracing::warn!("follow app {app_id}: {e}");
                        sink(Event::StoreError(e.clone()));
                    }
                    sink(Event::AppFollowed { app_id, result });
                }),
                Some(Command::MaybePaid) => st.maybe_paid = Some(tokio::time::Instant::now() + Duration::from_secs(3)),
                Some(Command::WebPageLeft { profiles, language }) => st.load_after_web(profiles, language, sink),
                Some(Command::LoadCart) => st.load_cart(sink),
                Some(Command::CartAdd { article, gift, gift_to }) => st.cart_add(article, gift, gift_to, sink),
                Some(Command::CartModify { line_item_id, gift, gift_to }) => st.cart_modify(line_item_id, gift, gift_to, sink),
                Some(Command::RequestFreeLicense { app_id }) => {
                    let (conn, sink) = (conn.clone(), sink.clone());
                    tokio::spawn(async move {
                        let result = match conn.request(emsg::CLIENT_REQUEST_FREE_LICENSE, &CMsgClientRequestFreeLicense { appids: vec![app_id] }).await {
                            Ok(p) => match p.body::<CMsgClientRequestFreeLicenseResponse>() {
                                // Steam answers OK even when it grants nothing (not free here).
                                Ok(r) if r.eresult() == 1 && (r.granted_appids.contains(&app_id) || !r.granted_packageids.is_empty()) => Ok(()),
                                Ok(r) if r.eresult() == 1 => Err("Steam didn't add it: this game isn't free in your region, or you already have it.".to_string()),
                                Ok(r) => Err(format!("Steam refused (error {})", r.eresult())),
                                Err(e) => Err(e.to_string()),
                            },
                            Err(e) => Err(e.to_string()),
                        };
                        sink(Event::FreeLicense { app_id, result });
                    });
                }
                Some(Command::CartRemove { line_item_id }) => st.cart_remove(line_item_id, sink),
                Some(Command::Hub(req)) => {
                    let (conn, me) = (conn.clone(), st.me);
                    st.with_web(sink, move |web, sink| crate::hub::handle(conn, me, web, req, sink));
                }
                Some(Command::Screenshots(req)) => {
                    let sink = sink.clone();
                    tokio::spawn(crate::screenshots::run(st.conn.clone(), st.me, st.cell_id, req, move |r| sink(Event::Screenshots(r))));
                }
                Some(Command::Recordings(req)) => {
                    let sink = sink.clone();
                    tokio::spawn(crate::recordings::run(st.me, req, move |r| sink(Event::Recordings(r))));
                }
                Some(Command::WebPage(req)) => st.with_web(sink, { let (conn, me) = (conn.clone(), st.me); move |web, sink| async move {
                    let web = web.unwrap_or_else(|_| std::sync::Arc::new(crate::market::Web::anonymous()));
                    let language = match &req {
                        crate::web_pages::Request::HubHead { language, .. } => language.clone(),
                        _ => String::new(),
                    };
                    let mut answer = crate::web_pages::handle(web, req).await;
                    if let Ok(crate::web_pages::Page::HubHead(head)) = &mut answer.result {
                        crate::hub::complete(&conn, me, &mut head.posts, &language).await;
                    }
                    sink(Event::WebPage(answer));
                } }),
                Some(Command::Typing { to }) => {
                    let conn = conn.clone();
                    tokio::spawn(async move {
                        let _: Result<CFriendMessagesSendMessageResponse, _> = conn
                            .call("FriendMessages.SendMessage#1", &CFriendMessagesSendMessageRequest {
                                steamid: Some(to), chat_entry_type: Some(2), ..Default::default()
                            })
                            .await;
                    });
                }
                Some(other) => {
                    // A copy of a half updated game would be of no use.
                    let backup = matches!(other, Command::BackupGame { .. });
                    if let Some(unhandled) = handle_storage_command(
                        other,
                        storage,
                        // A start that has done its work may still wait in the channel.
                        |id| st.busy(id) || !launch_rx.is_empty() || st.left_running(id),
                        |id| st.holds_files(id) || backup && st.half_updated(id),
                        |id| st.verifying.contains_key(&id),
                        st.playing(),
                        sink,
                    ) {
                        tracing::debug!("ignored while signed in: {unhandled:?}");
                    }
                }
            },
            Some(limits) = limits_rx.recv() => st.limits_told(limits, sink),
            _ = minute.tick() => st.count_minute(sink),
            Some(mut apps) = apps_rx.recv() => {
                st.leave_out_gone(&mut apps);
                st.keep_apps(&apps);
                st.show_apps(sink);
                // Installs queued while the saved library was showing go now.
                if !st.apps_fresh {
                    st.apps_fresh = true;
                    st.pump(sink, &dl_tx);
                }
                // Downloads that were running or queued when the app closed
                // carry on (files already on disk are checked and kept).
                if !st.downloads_restored {
                    st.downloads_restored = true;
                    st.restore_downloads(sink, &dl_tx);
                }
                st.cache_dirty = true;
                st.save_cache();
                if cfg!(target_os = "linux") {
                    let (conn, tx) = (st.conn.clone(), tools_tx.clone());
                    tokio::spawn(async move {
                        let list = pics::raw_app_info(&conn, crate::tools::MANIFESTS).await.map(|info| crate::tools::parse_list(&info)).unwrap_or_default();
                        if list.is_empty() {
                            tracing::warn!("Steam didn't send its list of Proton versions");
                        } else {
                            let _ = tx.send(list);
                        }
                    });
                }
                // Saves changed offline go up once the library has sent its
                // cloud settings for these games (a moment later).
                let tx = flush_tx.clone();
                tokio::spawn(async move {
                    tokio::time::sleep(Duration::from_secs(5)).await;
                    let _ = tx.send(());
                });
            }
            Some(list) = tools_rx.recv() => {
                st.tools = list.clone();
                sink(Event::SteamTools(list));
            }
            Some(()) = flush_rx.recv() => st.flush_cloud(sink, &closed_tx),
            Some(games) = closed_rx.recv() => st.settle_leftover(games, sink, &closed_tx),
            Some((app_id, result)) = dl_rx.recv() => {
                sink(st.download_ended(app_id, result));
                st.pump(sink, &dl_tx);
                st.save_downloads();
            }
            Some((app_id, dir, args)) = launch_rx.recv() => {
                st.preparing.remove(&app_id);
                launch_now!(app_id, dir, args)
            }
            Some((app_id, dir, args)) = sh_rx.recv() => {
                st.shader_jobs.remove(&app_id);
                st.launch_or_give_up(app_id, &dir, &args, sink, &exit_tx);
            }
            Some((app_id, dir, args)) = ws_rx.recv() => {
                st.preparing.remove(&app_id);
                launch_cloud!(app_id, dir, args)
            }
            Some((app_id, report)) = vf_rx.recv() => {
                st.verifying.remove(&app_id);
                sink(Event::VerifyFinished { app_id, result: Ok(report) });
            }
            Some(call) = ipc_rx.recv() => st.ipc_call(call, sink),
            Some((app_id, host_cloud_dir)) = exit_rx.recv() => {
                st.running.remove(&app_id);
                st.stop_flags.remove(&app_id);
                st.launch_layouts.remove(&app_id);
                st.official.remove(&app_id);
                offline::note_limited_open(st.me, app_id, None);
                if st.pad_users.remove(&app_id) {
                    crate::pads::stop();
                }
                if let Some(include_xbox) = st.vpad_users.remove(&app_id) {
                    crate::host_input::end(app_id);
                    crate::pads::stop_virtual_pads(include_xbox);
                }
                if let Some(token) = st.launch_tokens.remove(&app_id) {
                    launch::swap_exited(&token);
                    st.ipc.forget(&token);
                    crate::ipc::game_closed(&conn, &st.auth, app_id);
                }
                // Played while not connected: keep the time here (Steam never saw it).
                if let Some((start, offline_mode)) = st.unconnected_play.remove(&app_id) {
                    offline::record_play(st.me, offline::PlaySession { app_id, start, seconds: unix_now().saturating_sub(start), offline: offline_mode, reported: false });
                    st.send_offline_lists(sink);
                }
                // Like Steam: send changed saves up after the game closes,
                // or remember to once back online.
                match st.launched_dirs.remove(&app_id).or(host_cloud_dir) {
                    Some(dir) => st.settle_saves(app_id, &dir, sink),
                    None => st.launch_given_up(app_id, sink),
                }
                let had_rp = st.rich_presence.remove(&app_id).is_some_and(|p| !p.is_empty());
                // An empty list goes out even while blocked: the resync after a
                // block skips it, and Steam would keep the closed game.
                if st.remove_playing(app_id) && st.link == Link::Online && (!st.playing_blocked || st.playing.is_empty()) {
                    if had_rp && !st.playing.is_empty() {
                        let broadcast = rich_presence_broadcast_targets(&st.friends, &st.personas);
                        crate::ipc::rich_presence(&conn, app_id, &[], &broadcast);
                    }
                    let _ = games_played(&conn, st.me, &st.playing);
                }
                st.pages.forget(app_id);
                sink(Event::GameStopped { app_id });
                if st.drm_relaunch.remove(&app_id) {
                    sink(Event::RelaunchForSteamDrm { app_id });
                } else {
                    // The updates that kept away from it.
                    st.pump(sink, &dl_tx);
                }
            }
            _ = sleep_until(st.maybe_paid), if st.maybe_paid.is_some() && st.link == Link::Online => {
                st.maybe_paid = None;
                st.load_paid(sink);
            }
            _ = sleep_until(retry_at), if retry_at.is_some() && !connecting => {
                retry_at = None;
                connecting = true;
                let attempt = match st.link {
                    Link::Reconnecting { attempt, .. } => attempt,
                    _ => 1,
                };
                st.set_link(Link::Reconnecting { attempt, retry_in: 0 }, sink);
                let mut acc = store::find(&st.account).unwrap_or_else(|| account.clone());
                acc.refresh_token = st.refresh_token.clone();
                let tx = rc_tx.clone();
                tokio::spawn(async move {
                    let _ = tx.send(reconnect(acc).await);
                });
            }
            Some(result) = rc_rx.recv() => {
                connecting = false;
                match result {
                    // "Go offline" was picked while this attempt ran.
                    Ok((c, _, _)) if !st.want_online => {
                        let _ = c.send(emsg::CLIENT_LOG_OFF, &CMsgClientLogOff {});
                    }
                    Ok((c, e, info)) => {
                        events = e;
                        quiet_tx = None;
                        hb = tokio::time::interval(Duration::from_secs(info.heartbeat.clamp(5, 60) as u64));
                        hb.tick().await;
                        st.reconnected(c, info, sink);
                        let _ = flush_tx.send(());
                        st.pump(sink, &dl_tx);
                    }
                    Err(e) if is_transient(&e) => {
                        tracing::info!("still can't reach Steam: {e}");
                        match st.link {
                            // A "Go online" from offline mode that didn't work: stay offline.
                            Link::Reconnecting { .. } if st.from_offline => {
                                st.want_online = false;
                                st.from_offline = false;
                                st.set_link(Link::Offline, sink);
                                sink(Event::Error(format!("Couldn't connect to Steam: {e}")));
                            }
                            Link::Reconnecting { attempt, .. } => {
                                let next = attempt + 1;
                                let wait = backoff(next);
                                st.set_link(Link::Reconnecting { attempt: next, retry_in: wait }, sink);
                                retry_at = Some(tokio::time::Instant::now() + Duration::from_secs(wait as u64));
                            }
                            _ => {}
                        }
                    }
                    // The saved login doesn't work any more: sign in again.
                    Err(e) => return Ok(e.to_string()),
                }
            }
            Some((generation, dead)) = probe_rx.recv() => {
                if generation == st.generation {
                    st.probing = false;
                    if dead && st.link == Link::Online {
                        lost!("Steam stopped answering");
                    } else {
                        st.last_rx = std::time::Instant::now();
                    }
                }
            }
            // Steam only sends licenses at sign-in; new builds are found by asking.
            _ = library_tick.tick() => {
                if st.link == Link::Online && !st.licenses.is_empty() {
                    let (conn, licenses, tx, me) = (st.conn.clone(), st.licenses.clone(), apps_tx.clone(), st.me);
                    tokio::spawn(async move {
                        match pics::resolve(&conn, &licenses, me).await {
                            Ok(apps) => {
                                let _ = tx.send(apps);
                            }
                            Err(e) => tracing::warn!("library refresh failed: {e}"),
                        }
                    });
                }
            }
            _ = hb.tick() => {
                if st.link == Link::Online {
                    if conn.send(emsg::CLIENT_HEARTBEAT, &CMsgClientHeartBeat { send_reply: Some(false) }).is_err() {
                        lost!("the connection is closed");
                    } else if st.last_rx.elapsed() > Duration::from_secs(60) && !st.probing {
                        // Quiet for a minute: make sure the connection still works.
                        st.probing = true;
                        let (c, tx, generation) = (conn.clone(), probe_tx.clone(), st.generation);
                        tokio::spawn(async move {
                            let r = c.call::<_, CPlayerGetGameBadgeLevelsResponse>("Player.GetGameBadgeLevels#1", &CPlayerGetGameBadgeLevelsRequest { appid: Some(0) }).await;
                            let _ = tx.send((generation, matches!(r, Err(net::Error::Timeout | net::Error::Disconnected))));
                        });
                    }
                }
                st.keep_update_hours(local_hour(), sink, &dl_tx);
                if st.cache_dirty && st.cache_saved.elapsed() > Duration::from_secs(60) {
                    st.save_cache();
                }
            }
        }
        let _ = &quiet_tx;
    }
}

/// Wait until `at` (forever when `None`; the branch is disabled then anyway).
/// For answers that the player did not ask for: an error is only for the log, and
/// what was there before stays.
fn quiet(sink: &Sink) -> Sink {
    let sink = sink.clone();
    std::sync::Arc::new(move |event| match event {
        Event::StoreError(e) | Event::ProfilePage { result: Err(e), .. } | Event::Comments { result: Err(e), .. } | Event::Showcases { result: Err(e), .. } => tracing::warn!("asked again after a web page: {e}"),
        event => sink(event),
    })
}

async fn sleep_until(at: Option<tokio::time::Instant>) {
    match at {
        Some(t) => tokio::time::sleep_until(t).await,
        None => std::future::pending().await,
    }
}

static STARTUP_STATUS: std::sync::Mutex<Option<PersonaState>> = std::sync::Mutex::new(None);

/// The status to sign in with, whatever it was last time (`None`: as last time).
pub fn set_startup_status(s: Option<PersonaState>) {
    *STARTUP_STATUS.lock().unwrap() = s;
}

fn startup_status() -> Option<PersonaState> {
    *STARTUP_STATUS.lock().unwrap()
}

fn starting_status(setting: Option<PersonaState>, last: Option<PersonaState>) -> PersonaState {
    setting.or(last).unwrap_or(PersonaState::Online)
}

#[cfg(test)]
#[test]
fn startup_setting_wins_over_the_last_status() {
    use PersonaState::*;
    assert_eq!(starting_status(None, None), Online);
    assert_eq!(starting_status(None, Some(Away)), Away);
    assert_eq!(starting_status(Some(Invisible), Some(Online)), Invisible);
}

fn set_persona(conn: &Connection, s: PersonaState) -> Result<(), Error> {
    conn.send(
        emsg::CLIENT_CHANGE_STATUS,
        &CMsgClientChangeStatus {
            persona_state: Some(s.as_u32()),
            persona_set_by_user: Some(true),
            ..Default::default()
        },
    )?;
    Ok(())
}

/// Build the `CMsgClientGamesPlayed` payload for `ClientGamesPlayedWithDataBlob`
/// (EMsg 5410), including `owner_id` and `process_id` like the official client.
fn build_games_played(me: SteamId, games: &[(AppId, u32)]) -> CMsgClientGamesPlayed {
    let owner = model::account_id(me);
    CMsgClientGamesPlayed {
        games_played: games
            .iter()
            .map(|&(id, pid)| c_msg_client_games_played::GamePlayed {
                game_id: Some(id as u64),
                owner_id: (owner != 0).then_some(owner),
                process_id: (pid != 0).then_some(pid),
                ..Default::default()
            })
            .collect(),
        client_os_type: Some(OS_TYPE_WIN11),
        ..Default::default()
    }
}

/// `ClientGamesPlayedWithDataBlob`: the message Steam's client sends. With the
/// older `ClientGamesPlayed` (742) Steam marks you "In-Game" but shows no game.
fn games_played(conn: &Connection, me: SteamId, games: &[(AppId, u32)]) -> Result<(), Error> {
    conn.send(emsg::CLIENT_GAMES_PLAYED_WITH_DATA_BLOB, &build_games_played(me, games))?;
    Ok(())
}

/// Friends who should immediately receive a rich presence broadcast: accepted
/// friends whose state is not known to be offline.
fn rich_presence_broadcast_targets(
    friends: &HashMap<SteamId, Relationship>,
    personas: &HashMap<SteamId, Persona>,
) -> Vec<SteamId> {
    let mut ids: Vec<SteamId> = friends
        .iter()
        .filter(|(id, rel)| {
            **rel == Relationship::Friend
                && personas.get(*id).is_none_or(|p| p.state != PersonaState::Offline)
        })
        .map(|(&id, _)| id)
        .collect();
    ids.sort_unstable();
    ids
}

/// Whether a friend from Steam's friends list needs their persona requested.
/// The full list comes once per connection: ask for everyone then, since the
/// personas we have are from before (a lost connection, the offline cache) and
/// Steam sends a new connection no updates for friends it didn't ask about.
/// Later changes to the list only need the friends we don't know yet.
fn needs_persona(incremental: bool, known: Option<&Persona>) -> bool {
    !incremental || known.is_none_or(|p| p.name.is_empty())
}

fn is_individual(id: SteamId) -> bool {
    (id >> 52) & 0xF == 1
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// [`Online::saves_elsewhere`] with the Steam folder `root` and these libraries.
#[cfg(not(windows))]
fn saves_elsewhere_in(root: &std::path::Path, libraries: &[std::path::PathBuf], app: &OwnedApp, install_dir: &std::path::Path) -> Option<std::path::PathBuf> {
    let from = local::manage::prefix_left_in(app.app_id, &local::library_of_install_dir(install_dir)?, libraries)?;
    // A build for Linux keeps its saves elsewhere.
    matches!(launch::runs_on(app, install_dir, root), Some(launch::Runs::Windows(_))).then_some(from)
}

/// Why a game that isn't in the library can't start. `loaded`: the library is
/// complete (or offline, where nothing more will come), so waiting won't help.
fn missing_app_message(loaded: bool) -> &'static str {
    if loaded {
        "Steam doesn't list this game in your library, so Aurora can't start it. Check that you're signed in to the account that owns it."
    } else {
        "Library is still loading, try again in a moment"
    }
}

impl Online {
    /// Returns `Some` when the server ends the session.
    fn handle(
        &mut self,
        p: Packet,
        sink: &Sink,
        apps_tx: &mpsc::UnboundedSender<Vec<OwnedApp>>,
    ) -> Result<Option<Ended>, Error> {
        match p.emsg {
            emsg::CLIENT_LICENSE_LIST => {
                let list: CMsgClientLicenseList = p.body()?;
                let licenses: Vec<pics::License> = in_force(&list)
                    .map(|l| pics::License {
                        package_id: l.package_id(),
                        access_token: l.access_token(),
                        created_at: Some(l.time_created() as u64).filter(|t| *t > 0),
                        own: is_own(l, self.me),
                        subscription: Some(l.master_package_id()).filter(|p| *p != 0),
                    })
                    .collect();
                sink(Event::Licenses(own_packages(&list, self.me)));
                self.licenses = licenses.clone();
                self.gone.lock().unwrap().clear();
                let (conn, tx, sink, me) = (self.conn.clone(), apps_tx.clone(), sink.clone(), self.me);
                self.library_load.abort_all();
                self.library_load.spawn(async move {
                    // Steam sends the licenses once per connection, so without
                    // another try one lost answer leaves no library, and no
                    // game that can start, until the next sign-in.
                    let mut attempt = 0;
                    loop {
                        match pics::resolve(&conn, &licenses, me).await {
                            Ok(apps) => {
                                let _ = tx.send(apps);
                                return;
                            }
                            Err(e) => {
                                tracing::warn!("could not load the library: {e}");
                                if attempt == 0 {
                                    sink(Event::Error(format!("Could not load library: {e}")));
                                }
                            }
                        }
                        attempt += 1;
                        tokio::time::sleep(Duration::from_secs(backoff(attempt) as u64)).await;
                    }
                });
            }
            emsg::CLIENT_FRIENDS_LIST => {
                let list: CMsgClientFriendsList = p.body()?;
                if !list.bincremental() {
                    self.friends.clear();
                    self.clans.clear();
                }
                let mut new_ids = Vec::new();
                let (mut clans_changed, mut invited) = (!list.bincremental(), Vec::new());
                for f in &list.friends {
                    let id = f.ulfriendid();
                    // Steam puts the groups into the same list.
                    if is_clan(id) {
                        clans_changed = true;
                        match ClanRelationship::from_u32(f.efriendrelationship()) {
                            ClanRelationship::None => _ = self.clans.remove(&id),
                            rel => {
                                if rel == ClanRelationship::Invited {
                                    invited.push(id);
                                }
                                self.clans.insert(id, rel);
                            }
                        }
                        continue;
                    }
                    if !is_individual(id) {
                        continue;
                    }
                    let rel = Relationship::from_u32(f.efriendrelationship());
                    if rel == Relationship::None {
                        self.friends.remove(&id);
                    } else {
                        if needs_persona(list.bincremental(), self.personas.get(&id)) {
                            new_ids.push(id);
                        }
                        self.friends.insert(id, rel);
                    }
                }
                sink(Event::Friends(self.friends.iter().map(|(k, v)| (*k, *v)).collect()));
                if clans_changed {
                    sink(Event::Clans(self.clans.iter().map(|(k, v)| (*k, *v)).collect()));
                }
                if !invited.is_empty() {
                    // Name and picture come as for a person, the numbers as CLIENT_CLAN_STATE.
                    self.conn.send(emsg::CLIENT_REQUEST_FRIEND_DATA, &CMsgClientRequestFriendData { persona_state_requested: Some(CLAN_FLAGS), friends: invited.clone() })?;
                    self.conn.send(emsg::CLIENT_GET_CLAN_ACTIVITY_COUNTS, &CMsgClientGetClanActivityCounts { steamid_clans: invited })?;
                }
                self.cache_dirty = true;
                if !new_ids.is_empty() {
                    self.conn.send(
                        emsg::CLIENT_REQUEST_FRIEND_DATA,
                        &CMsgClientRequestFriendData {
                            persona_state_requested: Some(PERSONA_FLAGS),
                            friends: new_ids,
                        },
                    )?;
                }
            }
            emsg::CLIENT_CLAN_STATE => {
                let state: CMsgClientClanState = p.body()?;
                if let Some(n) = state.user_counts.as_ref().filter(|n| n.members() > 0) {
                    sink(Event::ClanCounts { clan: state.steamid_clan(), members: n.members(), online: n.online(), in_game: n.in_game() });
                }
            }
            // One that went out comes back as a change of the list of friends.
            emsg::CLIENT_ADD_FRIEND_RESPONSE => {
                let answer: CMsgClientAddFriendResponse = p.body()?;
                if answer.eresult() != 1 {
                    tracing::info!("Steam refused a friend invitation: {}", answer.eresult());
                    sink(Event::FriendRequestRefused);
                }
            }
            emsg::CLIENT_FRIENDS_GROUPS_LIST => crate::friend_categories::received(p.body()?).into_iter().for_each(|e| sink(e)),
            emsg::CLIENT_PLAYER_NICKNAME_LIST => {
                let list: CMsgClientPlayerNicknameList = p.body()?;
                let removal = list.removal();
                if !list.incremental() && !removal {
                    self.nicknames.clear();
                }
                let mut changed = Vec::new();
                for n in list.nicknames {
                    let id = n.steamid();
                    if removal || n.nickname().is_empty() {
                        self.nicknames.remove(&id);
                    } else {
                        self.nicknames.insert(id, n.nickname().to_string());
                    }
                    let entry = self.personas.entry(id).or_insert_with(|| Persona { steam_id: id, ..Default::default() });
                    entry.nickname = self.nicknames.get(&id).cloned();
                    changed.push(entry.clone());
                }
                sink(Event::Personas(changed));
            }
            emsg::CLIENT_PERSONA_STATE => {
                let msg: CMsgClientPersonaState = p.body()?;
                let mut changed = Vec::new();
                let mut games = Vec::new();
                for f in msg.friends {
                    let id = f.friendid();
                    let entry = self
                        .personas
                        .entry(id)
                        .or_insert_with(|| Persona { steam_id: id, ..Default::default() });
                    if let Some(n) = f.player_name {
                        entry.name = n;
                    }
                    if let Some(s) = f.persona_state {
                        entry.state = PersonaState::from_u32(s);
                    }
                    if let Some(g) = f.game_played_app_id {
                        entry.game_app_id = (g != 0).then_some(g);
                    }
                    // Some games only fill the 64-bit game id (app id in the low 24 bits).
                    if entry.game_app_id.is_none() {
                        if let Some(gid) = f.gameid.filter(|g| *g != 0) {
                            let app = (gid & 0xFF_FFFF) as AppId;
                            entry.game_app_id = (app != 0 && (gid >> 56) == 0).then_some(app);
                        }
                    }
                    if f.persona_state.is_some() || f.game_played_app_id.is_some() {
                        let status = f.rich_presence.iter().find(|kv| kv.key() == "status").map(|kv| kv.value().trim().to_string());
                        entry.rich_status = status.filter(|s| !s.is_empty() && !s.starts_with('#'));
                        // How to join them: server, lobby, or the game's own "connect" line.
                        entry.connect = f.rich_presence.iter().find(|kv| kv.key() == "connect").map(|kv| kv.value().trim().to_string()).filter(|c| !c.is_empty());
                        entry.server = match (f.game_server_ip.unwrap_or(0), f.game_server_port.unwrap_or(0)) {
                            (ip, port) if ip != 0 && port != 0 => Some(format!("{}:{port}", std::net::Ipv4Addr::from(ip))),
                            _ => None,
                        };
                        entry.lobby = f.game_lobby_id.filter(|l| *l != 0);
                        entry.broadcasting = f.broadcast_id.is_some_and(|b| b != 0);
                        let rich = f.rich_presence.iter().map(|kv| (kv.key().to_string(), kv.value().to_string())).collect();
                        self.friend_games.insert(id, (f.query_port.and_then(|p| p.try_into().ok()).unwrap_or(0), rich));
                    }
                    if let Some(nick) = self.nicknames.get(&id) {
                        entry.nickname = Some(nick.clone());
                    }
                    games.extend(entry.game_app_id);
                    if let Some(n) = f.game_name {
                        entry.game_name = (!n.is_empty()).then_some(n);
                    }
                    if let Some(h) = f.avatar_hash {
                        entry.avatar_hash = Some(hex(&h));
                    }
                    if let Some(t) = f.last_logoff {
                        entry.last_logoff = Some(t as u64);
                    }
                    if id == self.me {
                        let (name, avatar) = (entry.name.clone(), entry.avatar_hash.clone());
                        store::update(&self.account, |a| {
                            if !name.is_empty() {
                                a.persona_name = name;
                            }
                            a.avatar_hash = avatar.or(a.avatar_hash.take());
                        });
                    }
                    changed.push(entry.clone());
                }
                // Games we run see their friends' games and lobbies change, like with Steam.
                let running = self.ipc.running_apps();
                if !running.is_empty() {
                    for p in changed.iter().filter(|p| p.steam_id != self.me) {
                        let Some(rel) = self.friends.get(&p.steam_id) else { continue };
                        for app in &running {
                            self.ipc.push(*app, GameEvent::FriendChanged(self.game_friend(*app, p.steam_id, *rel)));
                        }
                    }
                }
                sink(Event::Personas(changed));
                self.cache_dirty = true;
                self.name_apps(games, sink);
            }
            crate::ipc::EMSG_MMS_LOBBY_DATA
            | crate::ipc::EMSG_MMS_LOBBY_CHAT
            | crate::ipc::EMSG_MMS_USER_JOINED_LOBBY
            | crate::ipc::EMSG_MMS_USER_LEFT_LOBBY
            | crate::ipc::EMSG_MMS_LOBBY_GAME_SERVER_SET
            | crate::ipc::EMSG_P2P_CONNECTION_INFO => {
                // Lobby changes, lobby chat and P2P signals for running games.
                if let Some((app_id, event)) = crate::ipc::game_event(&p) {
                    self.ipc.push(app_id, event);
                }
            }
            crate::ipc::EMSG_GAME_CONNECT_TOKENS => {
                let m: CMsgClientGameConnectTokens = p.body()?;
                self.auth.lock().unwrap().add_tokens(&m);
            }
            crate::ipc::EMSG_AUTH_LIST_ACK => {
                let m: CMsgClientAuthListAck = p.body()?;
                self.auth.lock().unwrap().on_ack(&m);
            }
            crate::ipc::EMSG_TICKET_AUTH_COMPLETE => {
                let m: CMsgClientTicketAuthComplete = p.body()?;
                self.auth.lock().unwrap().on_auth_complete(&m);
            }
            emsg::CLIENT_ACCOUNT_INFO => {
                let info: CMsgClientAccountInfo = p.body()?;
                let name = info.persona_name().to_string();
                store::update(&self.account, |a| a.persona_name = name.clone());
                let before = self.store_country();
                self.country = info.ip_country().to_string();
                if self.store_country() != before {
                    self.pages.forget_prices();
                }
                self.cache_dirty = true;
                sink(Event::AccountInfo { persona_name: name, country: info.ip_country().into() });
                // Ask for our own persona so the avatar shows up.
                self.conn.send(
                    emsg::CLIENT_REQUEST_FRIEND_DATA,
                    &CMsgClientRequestFriendData {
                        persona_state_requested: Some(PERSONA_FLAGS),
                        friends: vec![self.me],
                    },
                )?;
            }
            emsg::SERVICE_METHOD => {
                let name = p.header.target_job_name().to_string();
                if name.starts_with("SteamNotificationClient.NotificationsReceived") {
                    let n: proto::webui::CSteamNotificationNotificationsReceivedNotification = p.body()?;
                    let items: Vec<model::Notification> = n.notifications.iter().map(crate::notify::convert).collect();
                    if !items.is_empty() {
                        sink(Event::NotificationsArrived(items));
                    }
                    self.load_notifications(sink);
                } else if name.starts_with("SteamNotificationClient.PreferencesUpdated") {
                    let n: proto::webui::CSteamNotificationPreferencesUpdatedNotification = p.body()?;
                    sink(Event::NotifyPrefs(Some(crate::notify_prefs::read(&n.preferences))));
                } else if name.starts_with("FamilyGroupsClient.NotifyRunningApps") {
                    let n: proto::webui::CFamilyGroupsClientNotifyRunningAppsNotification = p.body()?;
                    self.family_running = n.running_apps.iter().map(|a| (a.appid(), a.playing_members.iter().map(|m| m.member_steamid()).collect())).collect();
                    sink(Event::FamilyRunning(self.family_running.clone()));
                } else if name.starts_with("ParentalClient.NotifySettingsChange") {
                    let n: proto::webui::CParentalParentalSettingsChangeNotification = p.body()?;
                    self.limits_sent(n.serialized_settings(), sink);
                } else if name.starts_with("ParentalClient.NotifyPlaytimeUsed") {
                    let n: proto::webui::CParentalPlaytimeUsedNotification = p.body()?;
                    self.limits.told_minutes(n.day_of_week(), n.minutes_used());
                } else if name.starts_with("AccountPrivateAppsClient.NotifyPrivateAppListChanged") {
                    let n: proto::webui::CAccountPrivateAppsClientNotifyPrivateAppListChangedNotification = p.body()?;
                    sink(private_apps(self.me, crate::private_apps::ids(n.private_apps)));
                } else if name.starts_with("FriendMessagesClient.IncomingMessage") {
                    let n: CFriendMessagesIncomingMessageNotification = p.body()?;
                    if !self.personas.contains_key(&n.steamid_friend()) {
                        // Somebody who is no friend: Steam does not tell who they are by itself.
                        self.conn.send(
                            emsg::CLIENT_REQUEST_FRIEND_DATA,
                            &CMsgClientRequestFriendData { persona_state_requested: Some(PERSONA_FLAGS), friends: vec![n.steamid_friend()] },
                        )?;
                    }
                    match n.chat_entry_type() {
                        1 => sink(Event::Message(crate::chat::message_from_notification(self.me, &n))),
                        2 => sink(Event::Typing { from: n.steamid_friend() }),
                        _ => {}
                    }
                } else if name.starts_with("FriendMessagesClient.MessageReaction") {
                    sink(crate::chat::reaction_from_notification(p.body()?));
                } else if self.voice.route(&name, &p, |from| self.may_ring(from)) {
                    // It is about voice chat, and has gone there.
                } else if name.starts_with("ChatRoomClient.") {
                    crate::chat_groups::handle_notification(&self.conn, self.me, &self.active_groups, &name, &p, sink)?;
                } else {
                    sink(Event::Unhandled { emsg: p.emsg, name });
                }
            }
            emsg::CLIENT_EMOTICON_LIST => sink(Event::Emoticons(crate::chat::emoticons(&p.body()?))),
            emsg::CLIENT_EMAIL_ADDR_INFO => {
                let e: CMsgClientEmailAddrInfo = p.body()?;
                sink(Event::Email { address: e.email_address().to_string(), validated: e.email_is_validated() });
            }
            emsg::CLIENT_GET_LEGACY_GAME_KEY_RESPONSE => {
                if let Some((app_id, result)) = cd_key(&p.body) {
                    sink(Event::CdKey { app_id, result });
                }
            }
            emsg::CLIENT_IS_LIMITED_ACCOUNT => sink(Event::LimitedAccount(p.body::<CMsgClientIsLimitedAccount>()?.bis_limited_account())),
            emsg::CLIENT_WALLET_INFO_UPDATE => {
                let w: CMsgClientWalletInfoUpdate = p.body()?;
                if w.has_wallet() {
                    let balance = w.balance64.unwrap_or(w.balance() as i64);
                    let pending = w.balance64_delayed.unwrap_or(w.balance_delayed() as i64);
                    if self.wallet_currency.replace(w.currency()) != Some(w.currency()) {
                        self.pages.forget_prices();
                    }
                    sink(Event::Wallet { balance, currency: w.currency(), pending });
                    self.load_wallet_country(sink);
                }
            }
            emsg::CLIENT_PLAYING_SESSION_STATE => {
                let state: CMsgClientPlayingSessionState = p.body()?;
                let was_blocked = self.playing_blocked;
                self.playing_blocked = state.playing_blocked();
                tracing::debug!(
                    "playing session state: blocked={}, playing_app={}",
                    self.playing_blocked,
                    state.playing_app()
                );
                if was_blocked && !self.playing_blocked && !self.playing.is_empty() {
                    self.sync_playing_presence();
                }
            }
            emsg::CLIENT_LOGGED_OFF => {
                let off: CMsgClientLoggedOff = p.body()?;
                // Maintenance or a busy server: reconnect instead of signing out.
                if matches!(off.eresult(), 3 | 16 | eresult::SERVICE_UNAVAILABLE | eresult::TRY_ANOTHER_CM) {
                    return Ok(Some(Ended::Dropped));
                }
                return Ok(Some(Ended::Logout(eresult::describe(off.eresult(), ""))));
            }
            other => sink(Event::Unhandled { emsg: other, name: emsg::name(other) }),
        }
        Ok(None)
    }

    fn send_message(&self, to: SteamId, text: String, sink: &Sink) {
        let (conn, sink, me) = (self.conn.clone(), sink.clone(), self.me);
        tokio::spawn(Self::send_direct_message(conn, sink, me, to, text));
    }

    fn send_chat_picture(&self, id: u64, recipient: crate::ChatRecipient, picture: crate::ChatPicture, spoiler: bool, sink: &Sink) {
        use crate::ChatUpload::{Done, Failed, Running};
        if self.link != Link::Online {
            sink(Event::ChatUpload { id, state: Failed("Steam is offline.".into()) });
            return;
        }
        sink(Event::ChatUpload { id, state: Running });
        self.with_web(sink, move |web, sink| async move {
            let result = async { crate::chat_attachments::upload(&*web?, recipient, &picture, spoiler).await }.await;
            sink(Event::ChatUpload { id, state: result.map_or_else(Failed, |()| Done) });
        });
    }

    /// Sends `text` as it was typed.
    async fn send_direct_message(conn: Connection, sink: Sink, me: SteamId, to: SteamId, text: String) {
        // Steam's client sends markup too. Without that, commands and emoticons may stay text.
        let text = model::chat::escape(&text);
        let r: Result<CFriendMessagesSendMessageResponse, _> = conn
            .call(
                "FriendMessages.SendMessage#1",
                &CFriendMessagesSendMessageRequest {
                    steamid: Some(to),
                    chat_entry_type: Some(1),
                    message: Some(text.clone()),
                    contains_bbcode: Some(true),
                    ..Default::default()
                },
            )
            .await;
        match r {
            Ok(r) => {
                let raw = if r.modified_message().is_empty() { &text } else { r.modified_message() };
                sink(Event::Message(model::ChatMessage::new(to, me, raw, (r.server_timestamp() as u64, r.ordinal()))))
            }
            Err(e) => sink(Event::Error(format!("Message not sent: {e}"))),
        }
    }

    fn with_progress(&self, app_id: AppId, f: impl FnOnce(&depot::Progress)) {
        if let Some((id, p)) = &self.active {
            if *id == app_id {
                f(p);
            }
        }
    }

    /// Pause the running download and the queue behind it, or let both go on.
    fn hold_downloads(&mut self, on: bool, sink: &Sink) {
        self.held = on;
        if on {
            self.auto_paused = false;
        }
        if let Some((_, p)) = &self.active {
            p.paused.store(on, std::sync::atomic::Ordering::Relaxed);
        }
        sink(Event::DownloadsHeld(on));
    }

    fn tell_queue(&self, sink: &Sink) {
        sink(Event::DownloadQueue(self.queue.iter().map(|r| crate::download::InstallRequest { waits: self.waits(r), ..r.clone() }).collect()));
    }

    /// Put a game into the queue. If it waits there or downloads already,
    /// another version, language or DLC that was chosen since counts from now
    /// on, and what is fetched already stays.
    fn add_download(&mut self, mut req: crate::download::InstallRequest) {
        use std::sync::atomic::Ordering::Relaxed;
        let app_id = req.app_id;
        self.failed.remove(&app_id);
        if !req.auto {
            self.asked_for(app_id);
        }
        let waits = self.queue.iter().position(|q| q.app_id == app_id);
        let Some(before) = waits.map(|i| &self.queue[i]).or(self.active_req.as_ref().filter(|r| r.app_id == app_id)) else {
            self.queue.push_back(req);
            return;
        };
        if req.platform.is_empty() {
            req.platform = before.platform.clone();
        }
        // There is nothing to choose for a tool.
        let app = self.apps.get(&app_id).filter(|a| !crate::tools::is_tool(a) && !(req.covers(before) && before.covers(&req)));
        let Some(app) = app else { return };
        req.recheck = before.recheck || !req.covers(before);
        // It goes on where it began.
        (req.library, req.steam_root) = (before.library.clone(), before.steam_root.clone());
        (req.fresh, req.fetched, req.auto) = (before.fresh, before.fetched, before.auto);
        if let Some((_, p)) = self.active.as_ref().filter(|(id, p)| *id == app_id && (!p.cancel.load(Relaxed) || p.set_aside.load(Relaxed))) {
            let owned = self.apps.keys().copied().collect();
            *p.next.lock().unwrap() = Some(crate::download::depots_of(app, &owned, &req));
            p.set_aside.store(true, Relaxed);
            p.cancel.store(true, Relaxed);
        }
        match waits {
            Some(i) => self.queue[i] = req,
            None => {
                self.active_req = None;
                self.queue.push_front(req);
            }
        }
    }

    /// The player wants this one: no longer an update that waits for its hours.
    fn asked_for(&mut self, app_id: AppId) {
        self.follow_games();
        self.active_req.iter_mut().chain(&mut self.queue).filter(|r| r.app_id == app_id).for_each(|r| r.auto = false);
    }

    /// The order that the player has put the queue in by moving one game. If
    /// that one is first now it is asked for, see [`Self::asked_for`].
    fn reorder_downloads(&mut self, order: &[AppId], moved: AppId) {
        let first = |st: &Self| st.queue.front().is_some_and(|r| r.app_id == moved);
        let before = first(self);
        self.queue = reorder(std::mem::take(&mut self.queue), order);
        if first(self) && !before {
            self.asked_for(moved);
        }
    }

    /// An update that runs by itself, but doesn't come next: its hours are over,
    /// or the player has said since that updates wait for them.
    fn waits(&self, r: &crate::download::InstallRequest) -> bool {
        r.auto && !(self.updates_open && self.update_rules.by_itself.get(&r.app_id).copied().unwrap_or(self.auto_downloads))
    }

    /// Whether this download may start now. One that nobody asked for keeps away
    /// from games that run, too: from its own always, from the others unless
    /// they allow it.
    fn may_go(&self, r: &crate::download::InstallRequest) -> bool {
        if storage_busy(&self.storage, r.app_id) {
            return false;
        }
        let rules = &self.update_rules;
        let alone = |game: &AppId| !rules.beside_game.get(game).copied().unwrap_or(rules.beside);
        // Any game may use a tool, and the official client updates it while it is open.
        let tool_held = || self.apps.get(&r.app_id).is_some_and(crate::tools::is_tool) && (self.playing() || launch::steam_running());
        let free = || !self.busy(r.app_id) && !self.running.keys().any(alone) && !self.left_running(r.app_id) && !tool_held();
        !r.auto || !self.waits(r) && free() && crate::download::recorded(r)
    }

    /// Whether a download of this game works on its files or comes next. One
    /// that only waits leaves them alone.
    fn holds_files(&self, app_id: AppId) -> bool {
        self.active.as_ref().is_some_and(|a| a.0 == app_id) || self.queue.iter().any(|q| q.app_id == app_id && !self.waits(q))
    }

    /// The files are of two builds: an update has made room before its end.
    fn half_updated(&self, app_id: AppId) -> bool {
        self.queue.iter().any(|q| q.app_id == app_id && q.fetched.0 > 0)
    }

    /// Automatic updates go with their games to another library, and are
    /// dropped when the game has gone or the official client has updated it.
    /// True if anything has changed.
    fn follow_games(&mut self) -> bool {
        let mut changed = false;
        let apps = &self.apps;
        self.queue.retain_mut(|r| {
            let due = |r: &crate::download::InstallRequest| apps.get(&r.app_id).is_none_or(|app| crate::download::still_due(r, app));
            let there = if r.auto { crate::download::follow(r).filter(|_| due(r)) } else { Some(false) };
            changed |= there.unwrap_or(true);
            there.is_some()
        });
        changed
    }

    /// Outside their hours an update that runs by itself goes back into the
    /// queue with what it has fetched. Once the hours begin, or whatever else was
    /// in the way is over, those that wait go on. One that is paused stays: it
    /// fetches nothing, and the queue behind it waits with it.
    fn keep_update_hours(&mut self, hour: u8, sink: &Sink, done: &mpsc::UnboundedSender<(AppId, Result<String, String>)>) {
        let open = crate::download::in_hours(self.update_rules.hours, hour);
        let changed = std::mem::replace(&mut self.updates_open, open) != open;
        let moved = self.follow_games();
        if moved {
            self.save_downloads();
        }
        let runs = self.active.as_ref().is_some_and(|(_, p)| !p.paused.load(std::sync::atomic::Ordering::Relaxed));
        if !open && runs && self.active_req.as_ref().is_some_and(|r| r.auto) {
            self.make_room(0);
            self.tell_queue(sink);
            self.save_downloads();
        } else if changed || moved || self.can_start() && self.queue.iter().any(|r| self.may_go(r)) {
            self.pump(sink, done);
        }
    }

    /// The running download goes into the queue at `place`, with what it has
    /// fetched, and stops: see [`Self::download_ended`].
    fn make_room(&mut self, place: usize) {
        use std::sync::atomic::Ordering::Relaxed;
        let Some((id, p)) = &self.active else { return };
        let Some(mut req) = self.active_req.take() else { return };
        let now = crate::download::status(*id, p, 0);
        if now.download_total > 0 {
            req.fetched = now.shown();
        }
        self.queue.insert(place, req);
        p.set_aside.store(true, Relaxed);
        p.cancel.store(true, Relaxed);
    }

    /// Stop a download, or take it out of the queue with what it has fetched.
    fn cancel_download(&mut self, app_id: AppId, sink: &Sink) {
        use std::sync::atomic::Ordering::Relaxed;
        self.with_progress(app_id, |p| {
            p.set_aside.store(false, Relaxed);
            p.cancel.store(true, Relaxed);
        });
        if self.active_req.as_ref().is_some_and(|r| r.app_id == app_id) {
            self.active_req = None;
        }
        let waited = self.queue.iter().position(|q| q.app_id == app_id).and_then(|i| self.queue.remove(i));
        if let Some(req) = waited.or_else(|| self.failed.remove(&app_id)) {
            self.discard(req);
        }
        self.save_downloads();
        self.tell_queue(sink);
    }

    /// These downloads have ended and are taken off the list.
    fn take_off(&mut self, ids: &[AppId]) {
        for req in ids.iter().filter_map(|id| self.failed.remove(id)).collect::<Vec<_>>() {
            self.discard(req);
        }
    }

    /// Delete what a download that was given up has left.
    fn discard(&self, req: crate::download::InstallRequest) {
        use std::sync::atomic::Ordering::Relaxed;
        let app_id = req.app_id;
        if let Some(app) = self.apps.get(&app_id).cloned() {
            // One that has just made room may not have stopped yet.
            let stopping = self.active.as_ref().filter(|a| a.0 == app_id).map(|a| a.1.clone());
            // Until it is gone, the game isn't installed again into the same folder.
            let changing = crate::tools::Changing::start(app_id, crate::tools::UNINSTALLING);
            tokio::spawn(async move {
                while stopping.as_ref().is_some_and(|p| !p.ended.load(Relaxed)) {
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
                let _ = tokio::task::spawn_blocking(move || crate::download::discard(&req, &app)).await;
                drop(changing);
            });
        }
    }

    /// Put a queued game first. The one that is downloading makes room: it goes
    /// into the queue behind it and stops, see [`Self::download_ended`]. True
    /// when the queue can move at once.
    fn start_download(&mut self, app_id: AppId, sink: &Sink) -> bool {
        use std::sync::atomic::Ordering::Relaxed;
        if self.held && self.is_downloading(app_id) {
            self.hold_downloads(false, sink);
        }
        self.asked_for(app_id);
        self.queue = reorder(std::mem::take(&mut self.queue), &[app_id]);
        let first = self.queue.front().is_some_and(|q| q.app_id == app_id);
        let free = match &self.active {
            Some(_) if first => {
                self.make_room(1);
                false
            }
            // It is the one that runs.
            Some((id, p)) if *id == app_id => {
                p.paused.store(false, Relaxed);
                false
            }
            active => active.is_none(),
        };
        self.tell_queue(sink);
        free
    }

    /// The running download has stopped: what that means for the player.
    fn download_ended(&mut self, app_id: AppId, result: Result<String, String>) -> Event {
        // With another choice for the same game it has to run once more.
        let ended = self.active.take().map(|a| a.1);
        let made_room = ended.as_ref().is_some_and(|p| p.set_aside.load(std::sync::atomic::Ordering::Relaxed) && p.next.lock().unwrap().is_none());
        // One that was cancelled has cleaned up after itself.
        let cancelled = ended.is_some_and(|p| p.cancel.load(std::sync::atomic::Ordering::Relaxed));
        self.failed.extend(self.active_req.take().filter(|_| result.is_err() && !cancelled).map(|req| (app_id, req)));
        self.auto_paused = false;
        if result.as_ref().is_err_and(|e| e == crate::download::SET_ASIDE) {
            return Event::DownloadsCleared(vec![app_id]);
        }
        if made_room {
            // It got to its end, or failed, before it could stop.
            self.queue.retain(|q| q.app_id != app_id);
        }
        Event::DownloadFinished { app_id, result }
    }

    /// Whether there is room for the next download.
    fn can_start(&self) -> bool {
        self.active.is_none() && !self.held && self.link == Link::Online && self.apps_fresh
    }

    /// Start the next queued download if nothing is running.
    fn pump(&mut self, sink: &Sink, done: &mpsc::UnboundedSender<(AppId, Result<String, String>)>) {
        // The queue is reported after the next game leaves it, so the one
        // that's downloading isn't also listed as "queued".
        if !self.can_start() {
            self.tell_queue(sink);
            return;
        }
        self.follow_games();
        let (mut req, app) = loop {
            let next = self.queue.iter().position(|r| self.may_go(r)).and_then(|at| self.queue.remove(at));
            self.tell_queue(sink);
            let Some(req) = next else { return };
            if let Some(app) = self.apps.get(&req.app_id).cloned() {
                break (req, app);
            }
            // The library is there: this account's licenses don't have it.
            // `done` is for the active download only, and this isn't one.
            let tool = req.app_id == local::REDISTRIBUTABLES || self.tools.iter().any(|t| t.app_id == req.app_id);
            let why = if tool { crate::tools::REFUSED } else { "Your library is still loading. Try again in a moment." };
            sink(Event::DownloadFinished { app_id: req.app_id, result: Err(why.into()) });
        };
        let app_id = req.app_id;
        let tool = crate::tools::is_tool(&app);
        if tool {
            crate::tools::complete(&mut req);
        }
        let changing = tool.then(|| crate::tools::Changing::start(app_id, crate::tools::DOWNLOADING));
        let (library, steam_open, playing) = (req.library.clone(), launch::steam_running(), self.playing());
        // Without a folder it fails in a moment, and says why.
        let dest = crate::download::game_folder(&req, &app).ok();
        req.fresh |= dest.as_ref().is_some_and(|d| crate::download::vacant(d));
        self.active_req = Some(req.clone());
        let progress = std::sync::Arc::new(depot::Progress::default());
        progress.limit_kbps.store(self.limit_kbps, std::sync::atomic::Ordering::Relaxed);
        progress.concurrency.store(self.concurrency, std::sync::atomic::Ordering::Relaxed);
        self.active = Some((app_id, progress.clone()));
        if let Some(asked) = self.with_steam.lock().unwrap().get_mut(&app_id) {
            asked.ours = Some(progress.clone());
        }
        let owned: std::collections::HashSet<AppId> = self.apps.keys().copied().collect();
        let (conn, cell, me, done, sink2) = (self.conn.clone(), self.download_cell.unwrap_or(self.cell_id), self.me, done.clone(), sink.clone());
        let host = self.download_host.clone();

        // The pages know at once that it has left the queue, and where it goes.
        sink(Event::Download(model::DownloadStatus { install_dir: dest.clone(), ..crate::download::status(app_id, &progress, 0) }));

        // Progress ticker: speed over a sliding window, ~2 updates per second.
        let (p2, sink3) = (progress.clone(), sink.clone());
        tokio::spawn(async move {
            // (time, bytes from the network, bytes on disk)
            let mut samples: std::collections::VecDeque<(std::time::Instant, u64, u64)> = Default::default();
            loop {
                tokio::time::sleep(Duration::from_millis(500)).await;
                let now = std::time::Instant::now();
                let net = p2.downloaded.load(std::sync::atomic::Ordering::Relaxed);
                // Real writes only: files found complete aren't disk activity.
                let disk = p2.written.load(std::sync::atomic::Ordering::Relaxed);
                samples.push_back((now, net, disk));
                while samples.len() > 10 {
                    samples.pop_front();
                }
                let (speed, disk_speed) = match (samples.front(), samples.back()) {
                    (Some(a), Some(b)) if b.0 > a.0 => {
                        let secs = (b.0 - a.0).as_secs_f64();
                        (((b.1 - a.1) as f64 / secs) as u64, (b.2.saturating_sub(a.2) as f64 / secs) as u64)
                    }
                    _ => (0, 0),
                };
                // Checked before sending: once a download has ended (failed
                // included), a late "Downloading" tick must not cover the result.
                if p2.ended.load(std::sync::atomic::Ordering::Relaxed) {
                    break;
                }
                let mut status = crate::download::status(app_id, &p2, speed);
                status.install_dir = dest.clone();
                status.disk_speed = disk_speed;
                sink3(Event::Download(status));
                if p2.phase() == depot::Phase::Done || p2.cancel.load(std::sync::atomic::Ordering::Relaxed) {
                    break;
                }
            }
        });
        tokio::spawn(async move {
            let ended = progress.clone();
            // A refusal ends the download like any other failure.
            let allowed = if tool {
                let check = move || crate::tools::may_change(&library, app_id, steam_open, playing);
                tokio::task::spawn_blocking(check).await.unwrap_or_else(|e| Err(e.to_string()))
            } else {
                Ok(())
            };
            let result = match allowed {
                Ok(()) => crate::download::run(conn, app, owned, req, cell, host, me, progress).await,
                Err(why) => Err(why),
            };
            drop(changing);
            ended.ended.store(true, std::sync::atomic::Ordering::Relaxed);
            let msg = result.map(|r| {
                format!(
                    "{} MB downloaded, {} MB reused, {} files unchanged",
                    r.downloaded_bytes / 1_048_576,
                    r.reused_bytes / 1_048_576,
                    r.skipped
                )
            });
            if let Err(e) = &msg {
                tracing::warn!("download {app_id} failed: {e}");
            }
            let _ = sink2;
            let _ = done.send((app_id, msg));
        });
    }

    /// Ask once for the names of those that aren't in our library.
    fn name_apps(&mut self, mut apps: Vec<AppId>, sink: &Sink) {
        apps.retain(|app| !self.apps.contains_key(app) && self.names_asked.insert(*app));
        if !apps.is_empty() {
            let (conn, sink) = (self.conn.clone(), sink.clone());
            tokio::spawn(async move {
                if let Ok(names) = pics::names(&conn, &apps).await {
                    sink(Event::AppNames(names));
                }
            });
        }
    }

    fn is_downloading(&self, app_id: AppId) -> bool {
        self.active.as_ref().is_some_and(|a| a.0 == app_id) || self.queue.iter().any(|q| q.app_id == app_id)
    }

    /// A game that this session started runs or is being prepared.
    fn playing(&self) -> bool {
        !self.running.is_empty() || !self.preparing.is_empty() || !self.shader_jobs.is_empty()
    }

    fn remove_tool(&self, tool: model::InstalledGame, sink: &Sink) {
        let app_id = tool.app_id;
        if self.holds_files(app_id) {
            sink(Event::ToolRemoved { app_id, result: Err("This tool is being downloaded.".into()) });
        } else if crate::tools::changing(app_id).is_none() {
            let changing = crate::tools::Changing::start(app_id, crate::tools::UNINSTALLING);
            let (sink, steam_open, playing) = (sink.clone(), launch::steam_running(), self.playing());
            tokio::task::spawn_blocking(move || {
                let result = crate::tools::may_change(&tool.library, app_id, steam_open, playing).and_then(|()| local::manage::uninstall(&tool));
                drop(changing);
                sink(Event::ToolRemoved { app_id, result });
            });
        }
    }

    /// Why a game that starts here has to wait for its Proton, its runtime or
    /// its redistributables: an event for the player. `None`: it can start.
    #[cfg(not(windows))]
    fn waits_for_tools(&self, app_id: AppId, install_dir: &std::path::Path, args: &crate::LaunchArgs, skip_cloud: bool) -> Option<Event> {
        let app = self.apps.get(&app_id).filter(|_| !self.running.contains_key(&app_id))?;
        // The official client brings its own.
        if matches!(self.game_launch_mode(app, install_dir, args.controller), crate::LaunchMode::OfficialSteam { .. }) {
            return None;
        }
        let root = local::find_steam_root()?;
        self.waits_for_tools_in(&root, app, install_dir, args, skip_cloud)
    }

    #[cfg(not(windows))]
    fn waits_for_tools_in(&self, root: &std::path::Path, app: &OwnedApp, install_dir: &std::path::Path, args: &crate::LaunchArgs, skip_cloud: bool) -> Option<Event> {
        let app_id = app.app_id;
        let without = self.without_tools.contains(&app_id);
        let paused = self.active.as_ref().is_some_and(|a| a.0 == local::REDISTRIBUTABLES && a.1.paused.load(std::sync::atomic::Ordering::Relaxed));
        if let Some(why) = crate::tools::busy(app, install_dir, root, !without && !paused) {
            return Some(Event::StoreError(why.into()));
        }
        // Offline nothing can be installed: start, or say what is missing.
        let mut missing = crate::tools::missing(app, install_dir, root, &self.apps, &self.tools)
            .filter(|m| self.link == Link::Online && !(m.optional && without))?;
        missing.coming = missing.items.iter().all(|i| self.is_downloading(i.app_id));
        if missing.coming && !missing.optional {
            return Some(Event::StoreError(crate::tools::DOWNLOADING.into()));
        }
        Some(Event::ToolsMissing { app_id, install_dir: install_dir.to_path_buf(), args: args.clone(), skip_cloud, missing })
    }

    /// The library that has the saves and settings of a game which would start
    /// with new ones, see [`local::manage::prefix_left_in`].
    #[cfg(not(windows))]
    fn saves_elsewhere(&self, app: &OwnedApp, install_dir: &std::path::Path) -> Option<std::path::PathBuf> {
        let root = local::find_steam_root()?;
        let libraries: Vec<_> = local::library_folders(&root).unwrap_or_default().into_iter().chain(local::extra_libraries()).collect();
        saves_elsewhere_in(&root, &libraries, app, install_dir)
    }

    #[cfg(windows)]
    fn saves_elsewhere(&self, _: &OwnedApp, _: &std::path::Path) -> Option<std::path::PathBuf> {
        None
    }

    #[cfg(windows)]
    fn waits_for_tools(&self, _: AppId, _: &std::path::Path, _: &crate::LaunchArgs, _: bool) -> Option<Event> {
        None
    }

    /// Unfinished downloads (running first, then the queue), per account.
    fn downloads_path(&self) -> std::path::PathBuf {
        store::config_dir().join(format!("downloads-{}.json", self.me))
    }

    fn save_downloads(&self) {
        let list: Vec<&crate::download::InstallRequest> = self.active_req.iter().chain(self.queue.iter()).collect();
        let path = self.downloads_path();
        if list.is_empty() {
            let _ = std::fs::remove_file(&path);
        } else if let Ok(text) = serde_json::to_string_pretty(&list) {
            if let Err(e) = store::write_private(&path, text.as_bytes()) {
                tracing::warn!("couldn't save {}: {e}", path.display());
            }
        }
    }

    fn restore_downloads(&mut self, sink: &Sink, done: &mpsc::UnboundedSender<(AppId, Result<String, String>)>) {
        // With automatic downloads off, don't resume by ourselves on startup;
        // the saved list stays on disk and comes back when they're turned on
        // again (or the player starts the game).
        if !self.auto_downloads {
            tracing::info!("automatic downloads are off; not resuming saved downloads");
            return;
        }
        let Ok(text) = std::fs::read_to_string(self.downloads_path()) else { return };
        let Ok(list) = serde_json::from_str::<Vec<crate::download::InstallRequest>>(&text) else { return };
        for req in list {
            let busy = self.active.as_ref().is_some_and(|a| a.0 == req.app_id) || self.queue.iter().any(|q| q.app_id == req.app_id);
            if !busy && self.apps.contains_key(&req.app_id) {
                tracing::info!("resuming the download of {}", req.app_id);
                self.queue.push_back(req);
            }
        }
        self.pump(sink, done);
        self.save_downloads();
    }

    #[allow(clippy::too_many_arguments)]
    #[allow(clippy::too_many_arguments)]
    fn workshop_query(&self, request_id: u64, app_id: AppId, query_type: u32, page: u32, search: String, days: u32, tags: Vec<String>, sink: &Sink) {
        let (conn, sink) = (self.conn.clone(), sink.clone());
        tokio::spawn(async move {
            let req = CPublishedFileQueryFilesRequest {
                query_type: Some(if search.trim().is_empty() { query_type } else { 12 }),
                page: Some(page.max(1)),
                numperpage: Some(30),
                creator_appid: Some(app_id),
                appid: Some(app_id),
                search_text: Some(search).filter(|s| !s.trim().is_empty()),
                days: Some(days).filter(|d| *d > 0),
                return_previews: Some(true),
                return_short_description: Some(true),
                return_vote_data: Some(true),
                return_tags: Some(true),
                requiredtags: tags,
                match_all_tags: Some(true),
                ..Default::default()
            };
            match conn.call::<_, CPublishedFileQueryFilesResponse>("PublishedFile.QueryFiles#1", &req).await {
                Ok(r) => {
                    let items = r
                        .publishedfiledetails
                        .iter()
                        .map(|d| model::WorkshopEntry {
                            id: d.publishedfileid(),
                            title: d.title().to_string(),
                            preview: Some(d.preview_url().to_string()).filter(|p| !p.is_empty()),
                            description: d.short_description().to_string(),
                            size: d.file_size(),
                            subscriptions: d.subscriptions() as u64,
                            favorited: d.favorited() as u64,
                            updated: d.time_updated() as u64,
                            votes_up: d.vote_data.as_ref().map(|v| v.votes_up()).unwrap_or(0),
                            votes_down: d.vote_data.as_ref().map(|v| v.votes_down()).unwrap_or(0),
                            tags: d.tags.iter().filter(|t| !t.adminonly()).map(|t| t.tag().to_string()).filter(|t| !t.is_empty()).collect(),
                        })
                        .collect();
                    sink(Event::WorkshopResults { request_id, total: r.total() as u64, items });
                }
                Err(e) => sink(Event::StoreError(e.to_string())),
            }
        });
    }

    fn workshop_options(&self) -> crate::workshop::SyncOptions {
        crate::workshop::SyncOptions {
            concurrency: self.concurrency,
            limit_kbps: self.limit_kbps,
            preferred_host: self.download_host.clone(),
        }
    }

    fn workshop_subscribe(&self, app_id: AppId, file_id: u64, sink: &Sink) {
        let (conn, sink, me, cell, root, opts) = (
            self.conn.clone(),
            sink.clone(),
            self.me,
            self.download_cell.unwrap_or(self.cell_id),
            self.steam_root.clone(),
            self.workshop_options(),
        );
        let push = self.ipc.pusher();
        tokio::spawn(async move {
            let result = subscribe_to(&conn, app_id, file_id).await;
            let ok = result.is_ok();
            sink(Event::WorkshopSubscribed { file_id, result });
            // Like Steam: an installed game gets the item right away.
            if ok {
                push(app_id, GameEvent::SubscriptionsChanged);
                sync_installed(conn, me, cell, root, app_id, vec![file_id], opts, sink).await;
            }
        });
    }

    /// Change many subscriptions at once: [`Command::WorkshopChange`].
    fn workshop_change(&self, app_id: AppId, change: Change, sink: &Sink) {
        let (conn, sink, me, cell, root, opts) = (
            self.conn.clone(),
            sink.clone(),
            self.me,
            self.download_cell.unwrap_or(self.cell_id),
            self.steam_root.clone(),
            self.workshop_options(),
        );
        let push = self.ipc.pusher();
        tokio::spawn(async move {
            let (mut on, mut off, mut failed, mut why) = (Vec::new(), Vec::new(), 0, String::new());
            match change {
                // One after the other: Steam gets no burst of a thousand questions.
                Change::Leave(items) => {
                    for (i, id) in items.into_iter().enumerate() {
                        match unsubscribe_from(&conn, app_id, id).await {
                            Ok(()) => off.push(id),
                            Err(e) => (failed, why) = (failed + 1, e),
                        }
                        if i % 10 == 9 {
                            sink(Event::WorkshopChanged { on: Vec::new(), off: off.clone() });
                        }
                    }
                }
                Change::Collection { id, count, only } => match crate::workshop::take_collection(&conn, me, app_id, id, only).await {
                    Ok(changed) => (on, off) = changed,
                    Err(e) => (failed, why) = (count, e),
                },
            }
            sink(Event::WorkshopChanged { on: on.clone(), off: off.clone() });
            let done = Event::WorkshopChangeDone { on: on.len(), off: off.len(), failed, why };
            if !off.is_empty() {
                // A later start without a connection must not have them any more.
                let gone = off.clone();
                crate::game_ugc::change_list(&list_root(&root), app_id, me, move |list| list.retain(|s| !gone.contains(&s.id))).await;
            }
            if !on.is_empty() || !off.is_empty() {
                push(app_id, GameEvent::SubscriptionsChanged);
            }
            if !off.is_empty()
                && let Some(library) = library_with(root.clone(), app_id).await
            {
                crate::workshop::remove(app_id, &library, off).await;
            }
            // The page of the default theme lists the files.
            sink(done);
            if !on.is_empty() {
                sync_installed(conn, me, cell, root, app_id, on, opts, sink).await;
            }
        });
    }

    /// Download `items` (or every subscribed item) for an installed game.
    fn sync_workshop(&self, app_id: AppId, items: Vec<u64>, sink: &Sink) {
        let (conn, sink, me, cell, root, opts) = (
            self.conn.clone(),
            sink.clone(),
            self.me,
            self.download_cell.unwrap_or(self.cell_id),
            self.steam_root.clone(),
            self.workshop_options(),
        );
        tokio::spawn(sync_installed(conn, me, cell, root, app_id, items, opts, sink));
    }

    fn load_discovery_queue(&self, country: String, rebuild: bool, sink: &Sink) {
        let (conn, sink, me) = (self.conn.clone(), sink.clone(), self.me);
        tokio::spawn(async move {
            let result = crate::discovery::queue(&conn, &country, rebuild).await;
            sink(Event::DiscoveryQueue(result));
            if let Ok(followed) = crate::discovery::followed(&conn, me).await {
                sink(Event::FollowedApps(followed));
            }
        });
    }

    /// Change which games are private, if asked, then read the list. After a
    /// refusal that puts the old marks back.
    fn load_private_apps(&self, change: Option<(Vec<AppId>, bool)>, sink: &Sink) {
        let (conn, sink, me) = (self.conn.clone(), sink.clone(), self.me);
        if let Some((app_ids, private)) = change.clone() {
            sink(Event::PrivateAppsChanging { app_ids, private });
        }
        tokio::spawn(async move {
            if let Some((app_ids, private)) = change
                && let Err(e) = crate::private_apps::set(&conn, &app_ids, private).await
            {
                tracing::warn!("private games: {e}");
                sink(Event::StoreError("Steam didn't change the game's privacy. Try again in a moment.".into()));
            }
            let list = crate::private_apps::list(&conn).await.inspect_err(|e| tracing::warn!("private games: {e}"));
            sink(list.map_or(Event::PrivateApps(None), |list| private_apps(me, list)));
        });
    }

    /// Change where notifications show, if asked, or read it. After a refusal
    /// the choices are read again, which puts the old ones back.
    fn load_notify_prefs(&self, change: Option<model::NotifyPrefs>, sink: &Sink) {
        let (conn, sink) = (self.conn.clone(), sink.clone());
        if change.is_some() {
            sink(Event::NotifyPrefs(change.clone()));
        }
        tokio::spawn(async move {
            if let Some(prefs) = change {
                let Err(e) = crate::notify_prefs::set(&conn, &prefs).await else { return };
                tracing::warn!("notification choices: {e}");
                sink(Event::StoreError(NOT_SAVED.into()));
            }
            let prefs = crate::notify_prefs::list(&conn).await.inspect_err(|e| tracing::warn!("notification choices: {e}"));
            sink(Event::NotifyPrefs(prefs.ok()));
        });
    }

    /// The same for the emails that the account refuses.
    fn load_email_opt_out(&self, change: Option<model::EmailOptOut>, sink: &Sink) {
        let (conn, sink) = (self.conn.clone(), sink.clone());
        if let Some(out) = change.clone() {
            sink(Event::EmailOptOut(Ok(out)));
        }
        tokio::spawn(async move {
            if let Some(out) = change {
                let Err(e) = crate::notify_prefs::set_emails(&conn, &out).await else { return };
                tracing::warn!("email choices: {e}");
                sink(Event::StoreError(NOT_SAVED.into()));
            }
            sink(Event::EmailOptOut(crate::notify_prefs::emails(&conn).await));
        });
    }

    fn load_wishlist(&self, sink: &Sink) {
        let (conn, sink, me) = (self.conn.clone(), sink.clone(), self.me);
        tokio::spawn(async move {
            use proto::webui::*;
            match conn.call::<_, CWishlistGetWishlistResponse>("Wishlist.GetWishlist#1", &CWishlistGetWishlistRequest { steamid: Some(me) }).await {
                Ok(r) => sink(Event::Wishlist(wishlist_in_order(&r.items))),
                Err(e) => sink(Event::StoreError(e.to_string())),
            }
        });
    }

    /// The same service as for the account's own, with another SteamID.
    fn load_user_wishlist(&self, steam_id: SteamId, sink: &Sink) {
        let (conn, sink) = (self.conn.clone(), sink.clone());
        tokio::spawn(async move {
            use proto::webui::*;
            let answer = conn.call::<_, CWishlistGetWishlistResponse>("Wishlist.GetWishlist#1", &CWishlistGetWishlistRequest { steamid: Some(steam_id) }).await;
            sink(Event::UserWishlist { steam_id, result: wishlist_shown(answer) });
        });
    }

    /// Add to or remove from the wishlist the way the store page does (Steam
    /// can refuse the wishlist service from a client), with the service as a
    /// fallback. Steam's list is sent again afterwards either way.
    fn wishlist_change(&self, app_id: AppId, add: bool, sink: &Sink) {
        sink(Event::WishlistChanging { app_id, add });
        let (conn, me) = (self.conn.clone(), self.me);
        self.with_web(sink, move |web, sink| async move {
            use proto::webui::*;
            let via_web = match &web {
                Ok(w) => {
                    let url = format!("https://store.steampowered.com/api/{}", if add { "addtowishlist" } else { "removefromwishlist" });
                    match w.http.post(url).form(&[("sessionid", w.session_id.clone()), ("appid", app_id.to_string())]).send().await {
                        Ok(r) => r.json::<serde_json::Value>().await.ok().and_then(|v| v.get("success").and_then(|s| s.as_bool().or_else(|| s.as_i64().map(|n| n == 1)))).unwrap_or(false),
                        Err(_) => false,
                    }
                }
                Err(_) => false,
            };
            if !via_web {
                let r = if add {
                    conn.call::<_, CWishlistAddToWishlistResponse>("Wishlist.AddToWishlist#1", &CWishlistAddToWishlistRequest { appid: Some(app_id), navdata: None }).await.map(|_| ())
                } else {
                    conn.call::<_, CWishlistRemoveFromWishlistResponse>("Wishlist.RemoveFromWishlist#1", &CWishlistRemoveFromWishlistRequest { appid: Some(app_id) }).await.map(|_| ())
                };
                if let Err(e) = r {
                    tracing::warn!("wishlist {}: {e}", if add { "add" } else { "remove" });
                    sink(Event::StoreError(if add {
                        "Couldn't add it to your wishlist. Try again in a moment.".into()
                    } else {
                        "Couldn't remove it from your wishlist. Try again in a moment.".into()
                    }));
                }
            }
            if let Ok(r) = conn.call::<_, CWishlistGetWishlistResponse>("Wishlist.GetWishlist#1", &CWishlistGetWishlistRequest { steamid: Some(me) }).await {
                sink(Event::Wishlist(wishlist_in_order(&r.items)));
            }
        });
    }

    fn wishlist_move(&self, app_id: AppId, to: usize, sink: &Sink) {
        let (conn, me) = (self.conn.clone(), self.me);
        self.with_web(sink, move |web, sink| async move {
            use proto::webui::*;
            let current = match conn.call::<_, CWishlistGetWishlistResponse>("Wishlist.GetWishlist#1", &CWishlistGetWishlistRequest { steamid: Some(me) }).await {
                Ok(r) => r.items,
                Err(e) => {
                    sink(Event::StoreError(e.to_string()));
                    return;
                }
            };
            let ranked: Vec<crate::wishlist::Ranked> =
                current.iter().map(|i| crate::wishlist::Ranked { app_id: i.appid(), priority: i.priority(), added: i.date_added() as u64 }).collect();
            let updates = crate::wishlist::move_updates(&ranked, app_id, to);
            let save = if updates.is_empty() {
                Ok(())
            } else {
                match &web {
                    Ok(w) => crate::wishlist::reorder(w, &updates).await,
                    Err(e) => Err(e.clone()),
                }
            };
            if let Err(e) = save {
                tracing::warn!("wishlist move {app_id} -> {to}: {e}");
                sink(Event::StoreError("Couldn't save your wishlist's order. Try again in a moment.".into()));
                sink(Event::Wishlist(wishlist_in_order(&current)));
                return;
            }
            match conn.call::<_, CWishlistGetWishlistResponse>("Wishlist.GetWishlist#1", &CWishlistGetWishlistRequest { steamid: Some(me) }).await {
                Ok(r) => sink(Event::Wishlist(wishlist_in_order(&r.items))),
                Err(_) => sink(Event::Wishlist(wishlist_in_order(&current))),
            }
        });
    }

    fn store_country(&self) -> Option<String> {
        model::store_country(&self.wallet_country.lock().unwrap(), self.wallet_currency, &self.country)
    }

    /// The country the cart prices in: the wallet's (like Steam's client),
    /// else where Steam sees us. Steam needs it to add anything.
    fn cart_country(&self) -> Option<String> {
        self.store_country().map(|c| c.to_uppercase())
    }

    /// Asked with every news of the wallet: a purchase abroad can move it to
    /// another country. After a failure the country known before stays.
    fn load_wallet_country(&self, sink: &Sink) {
        let (conn, sink, known, pages) = (self.conn.clone(), sink.clone(), self.wallet_country.clone(), self.pages.clone());
        tokio::spawn(async move {
            match crate::account::wallet_country(&conn).await {
                Ok(Some(country)) => {
                    if std::mem::replace(&mut *known.lock().unwrap(), country.clone()) != country {
                        pages.forget_prices();
                        sink(Event::WalletCountry(country));
                    }
                }
                Ok(None) => tracing::info!("Steam names no country for the wallet"),
                Err(e) => tracing::warn!("country of the wallet: {e}"),
            }
        });
    }

    /// What a payment changes. The library follows the licenses, which Steam sends by itself.
    fn load_paid(&self, sink: &Sink) {
        let quiet = quiet(sink);
        self.load_cart(&quiet);
        self.load_wallet(&quiet);
        self.load_wishlist(&quiet);
    }

    /// See [`Command::WebPageLeft`].
    fn load_after_web(&self, profiles: Vec<SteamId>, language: String, sink: &Sink) {
        if self.link != Link::Online {
            return;
        }
        sink(Event::WebPageLeft { profiles: profiles.clone() });
        self.load_paid(sink);
        for profile in &profiles {
            self.load_profile(*profile, sink);
        }
        let (conn, me, quiet) = (self.conn.clone(), self.me, quiet(sink));
        self.with_web(&quiet, move |web, sink| async move {
            if let Ok(followed) = crate::discovery::followed(&conn, me).await {
                sink(Event::FollowedApps(followed));
            }
            // Signed out, these would show less than what is there.
            let Ok(web) = web else { return };
            for profile in profiles {
                sink(Event::ProfilePage { steam_id: profile, result: crate::profile_page::load(Some(&web), profile, &language).await });
                sink(Event::Comments { steam_id: profile, result: crate::social::comments(Some(&web), profile, 0).await });
                sink(Event::Showcases { steam_id: profile, result: crate::showcases::load(&conn, profile, &language).await });
            }
        });
    }

    fn load_wallet(&self, sink: &Sink) {
        let (conn, sink) = (self.conn.clone(), sink.clone());
        tokio::spawn(async move {
            match crate::account::wallet(&conn).await {
                Ok(Some((balance, currency, pending))) => sink(Event::Wallet { balance, currency, pending }),
                Ok(None) => {}
                Err(e) => tracing::warn!("wallet: {e}"),
            }
        });
    }

    fn load_cart(&self, sink: &Sink) {
        let (conn, sink, country) = (self.conn.clone(), sink.clone(), self.cart_country());
        tokio::spawn(async move {
            use proto::webui::*;
            match conn.call::<_, CAccountCartGetCartResponse>("AccountCart.GetCart#1", &CAccountCartGetCartRequest { user_country: country }).await {
                Ok(r) => sink(Event::Cart(cart_lines(r.cart))),
                Err(e) => sink(Event::StoreError(e.to_string())),
            }
        });
    }

    fn cart_add(&self, article: model::Article, gift: bool, gift_to: Option<SteamId>, sink: &Sink) {
        let (conn, sink, country) = (self.conn.clone(), sink.clone(), self.cart_country());
        tokio::spawn(async move {
            use proto::webui::*;
            let req = CAccountCartAddItemsToCartRequest { user_country: country, items: vec![cart_item(article, gift, gift_to)], ..Default::default() };
            match conn.call::<_, CAccountCartAddItemsToCartResponse>("AccountCart.AddItemsToCart#1", &req).await {
                Ok(r) => {
                    let lines = cart_lines(r.cart);
                    // Steam can answer "OK" without adding anything: check.
                    let added = !r.line_item_ids.is_empty() && lines.iter().any(|l| r.line_item_ids.contains(&l.line_item_id));
                    if !added {
                        tracing::warn!("cart: {article:?} not added (line items {:?})", r.line_item_ids);
                        sink(Event::StoreError("Steam didn't add it to your cart. It may not be sold in your region, or gifting it isn't allowed.".into()));
                    }
                    sink(Event::Cart(lines));
                }
                Err(e) => sink(Event::StoreError(format!("Couldn't add it to your cart: {e}"))),
            }
        });
    }

    fn cart_modify(&self, line_item_id: u64, gift: bool, gift_to: Option<SteamId>, sink: &Sink) {
        let (conn, sink, country) = (self.conn.clone(), sink.clone(), self.cart_country());
        tokio::spawn(async move {
            use proto::webui::*;
            let gift = gift || gift_to.is_some();
            let req = CAccountCartModifyLineItemRequest {
                line_item_id: Some(line_item_id),
                user_country: country,
                // No recipient (or "For my account") clears it.
                gift_info: Some(CartGiftInfo { accountid_giftee: Some(gift_to.map(|id| model::account_id(id) as i32).unwrap_or(0)), ..Default::default() }),
                flags: Some(AccountCartLineItemFlags { is_gift: Some(gift), is_private: None }),
                ..Default::default()
            };
            match conn.call::<_, CAccountCartModifyLineItemResponse>("AccountCart.ModifyLineItem#1", &req).await {
                Ok(r) => sink(Event::Cart(cart_lines(r.cart))),
                Err(e) => sink(Event::StoreError(format!("Couldn't change that cart item: {e}"))),
            }
        });
    }

    fn cart_remove(&self, line_item_id: u64, sink: &Sink) {
        let (conn, sink, country) = (self.conn.clone(), sink.clone(), self.cart_country());
        tokio::spawn(async move {
            use proto::webui::*;
            match conn.call::<_, CAccountCartRemoveItemFromCartResponse>("AccountCart.RemoveItemFromCart#1", &CAccountCartRemoveItemFromCartRequest { line_item_id: Some(line_item_id), user_country: country }).await {
                Ok(r) => sink(Event::Cart(cart_lines(r.cart))),
                Err(e) => sink(Event::StoreError(e.to_string())),
            }
        });
    }

    /// What has to be accepted before `app` can be installed or played. Their
    /// texts can only be read online: offline a game starts without the question,
    /// which comes with the next start.
    fn agreements_left(&self, app: &OwnedApp) -> Vec<model::Agreement> {
        if self.link != Link::Online || app.agreements.is_empty() || self.running.contains_key(&app.app_id) {
            return Vec::new();
        }
        let root = self.steam_root.clone().or_else(local::find_steam_root);
        crate::agreements::waiting(app, self.me, root.as_deref(), &self.country)
    }

    fn load_cd_key(&self, app_id: AppId, key: &model::CdKey, sink: &Sink) {
        let of = key.of.unwrap_or(app_id);
        let body: Vec<u8> = [of.to_le_bytes(), key.system.to_le_bytes()].concat();
        if let Err(e) = self.conn.send_struct(emsg::CLIENT_GET_LEGACY_GAME_KEY, &body) {
            sink(Event::CdKey { app_id: of, result: Err(e.to_string()) });
        }
    }

    fn activate_key(&self, key: String, sink: &Sink) {
        let (conn, sink) = (self.conn.clone(), sink.clone());
        tokio::spawn(async move {
            let req = CStoreRegisterCdKeyRequest {
                activation_code: Some(key.trim().to_string()),
                purchase_platform: None,
                is_request_from_client: Some(true),
            };
            let result = match conn.call_packet("Store.RegisterCDKey#1", &req).await {
                Ok(p) => {
                    let body: CStoreRegisterCdKeyResponse = p.body().unwrap_or_default();
                    let detail = body.purchase_result_details();
                    let items: Vec<String> = body
                        .purchase_receipt_info
                        .as_ref()
                        .map(|r| r.line_items.iter().map(|l| l.line_item_description().to_string()).collect())
                        .unwrap_or_default();
                    if p.eresult() == eresult::OK && detail == 0 {
                        Ok(items)
                    } else {
                        Err(key_error(detail, p.eresult()))
                    }
                }
                Err(e) => Err(e.to_string()),
            };
            sink(Event::KeyActivated(result));
        });
    }

    fn load_profile(&self, steam_id: SteamId, sink: &Sink) {
        let (conn, sink) = (self.conn.clone(), sink.clone());
        tokio::spawn(async move {
            let mut info = model::ProfileInfo { steam_id, ..Default::default() };
            let items: Result<CPlayerGetProfileItemsEquippedResponse, _> = conn
                .call(
                    "Player.GetProfileItemsEquipped#1",
                    &CPlayerGetProfileItemsEquippedRequest { steamid: Some(steam_id), language: Some("english".into()) },
                )
                .await;
            if let Ok(items) = items {
                equip(&mut info, &items);
            }
            let custom: Result<CPlayerGetProfileCustomizationResponse, _> = conn
                .call("Player.GetProfileCustomization#1", &CPlayerGetProfileCustomizationRequest { steamid: Some(steam_id), ..Default::default() })
                .await;
            if let Ok(c) = custom {
                info.theme = c.profile_theme.as_ref().map(|t| t.theme_id().to_string()).unwrap_or_default();
            }
            let reply = conn
                .request(emsg::CLIENT_FRIEND_PROFILE_INFO, &CMsgClientFriendProfileInfo { steamid_friend: Some(steam_id) })
                .await;
            if let Ok(r) = reply.and_then(|p| p.body::<CMsgClientFriendProfileInfoResponse>()) {
                info.real_name = r.real_name().into();
                info.summary = r.summary().into();
                info.location = [r.city_name(), r.state_name(), r.country_name()]
                    .into_iter()
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>()
                    .join(", ");
                info.member_since = Some(r.time_created() as u64).filter(|t| *t > 0);
            }
            (info.visibility, info.vac_banned) = public_summary(steam_id).await;
            sink(Event::Profile(info));
        });
    }

    /// Your own inventory comes over the connection, everybody else's from Steam's website.
    fn load_inventory(&self, steam_id: SteamId, app_id: AppId, context_id: u64, language: String, sink: &Sink) {
        let reads = self.inventory_reads.clone();
        let Some((inv, start)) = reads.begin((steam_id, app_id, context_id)) else { return };
        if steam_id != self.me {
            return self.with_web(sink, move |web, sink| async move {
                let web = web.ok();
                let (inv, rest) = read_inventory(inv, start, |start| crate::market::others_inventory(web.as_deref(), steam_id, app_id, context_id, &language, start)).await;
                reads.end(&inv, rest);
                sink(Event::Inventory(inv));
            });
        }
        let (conn, sink) = (self.conn.clone(), sink.clone());
        tokio::spawn(async move {
            let (inv, _) = read_inventory(inv, start, |start| {
                let req = CEconGetInventoryItemsWithDescriptionsRequest {
                    steamid: Some(steam_id),
                    appid: Some(app_id),
                    contextid: Some(context_id),
                    get_descriptions: Some(true),
                    language: Some(language.clone()),
                    start_assetid: start,
                    count: Some(2000),
                    ..Default::default()
                };
                let conn = conn.clone();
                async move {
                    conn.call::<_, CEconGetInventoryItemsWithDescriptionsResponse>("Econ.GetInventoryItemsWithDescriptions#1", &req).await.map_err(|e| match e {
                        net::Error::EResult(code, _) if code == eresult::ACCESS_DENIED => "private".into(),
                        e => e.to_string(),
                    })
                }
            })
            .await;
            // It starts again at the first page: an item may have been sold since.
            reads.end(&inv, None);
            sink(Event::Inventory(inv));
        });
    }

    /// Run `f` with the signed-in web session (made on first use).
    fn with_web<F, Fut>(&self, sink: &Sink, f: F)
    where
        F: FnOnce(Result<std::sync::Arc<crate::market::Web>, String>, Sink) -> Fut + Send + 'static,
        Fut: std::future::Future<Output = ()> + Send + 'static,
    {
        tokio::spawn(self.web_task(sink, f));
    }

    /// The same for prices: nothing of it is left once the session has ended.
    fn ask_market<F, Fut>(&mut self, sink: &Sink, f: F)
    where
        F: FnOnce(Result<std::sync::Arc<crate::market::Web>, String>, Sink) -> Fut + Send + 'static,
        Fut: std::future::Future<Output = ()> + Send + 'static,
    {
        while self.prices.try_join_next().is_some() {}
        self.prices.spawn(self.web_task(sink, f));
    }

    fn web_task<F, Fut>(&self, sink: &Sink, f: F) -> impl Future<Output = ()> + Send + use<F, Fut>
    where
        F: FnOnce(Result<std::sync::Arc<crate::market::Web>, String>, Sink) -> Fut + Send + 'static,
        Fut: std::future::Future<Output = ()> + Send + 'static,
    {
        let (conn, sink, me, refresh, cache) = (self.conn.clone(), sink.clone(), self.me, self.refresh_token.clone(), self.web.clone());
        async move {
            let web = crate::market::web(&conn, me, &refresh, &cache).await;
            if let Err(e) = &web {
                tracing::warn!("web sign-in: {e}");
            }
            f(web, sink).await;
        }
    }

    /// Go into the chat of a group. A second click while the first one is on its
    /// way asks for nothing.
    fn join_clan_chat(&self, clan: SteamId, sink: &Sink) {
        if !self.clan_chats.lock().unwrap().insert(clan) {
            return;
        }
        let (conn, me, active, asked, sink) = (self.conn.clone(), self.me, self.active_groups.clone(), self.clan_chats.clone(), sink.clone());
        tokio::spawn(async move {
            match crate::community_actions::chat_of(&conn, clan).await {
                Ok(id) => _ = crate::chat_groups::join_group(conn, me, active, Some(id), None, None, sink).await,
                Err(e) => sink(Event::Error(e)),
            }
            asked.lock().unwrap().remove(&clan);
        });
    }

    fn load_inventory_apps(&self, steam_id: SteamId, sink: &Sink) {
        self.with_web(sink, move |web, sink| async move {
            let (result, rules) = crate::market::inventory_apps(web.as_deref().ok(), steam_id).await;
            if let Some(rules) = rules {
                sink(Event::FeeRules(rules));
            }
            if let Err(e) = &result {
                tracing::info!("inventory list for {steam_id}: {e}");
            }
            sink(Event::InventoryApps { steam_id, result });
        });
    }

    fn market_price(&mut self, app_id: AppId, hash_name: String, currency: i32, country: String, full: bool, sink: &Sink) {
        self.ask_market(sink, move |web, sink| async move {
            let result = crate::market::price(web.as_deref().ok(), app_id, &hash_name, currency, &country, full).await;
            sink(Event::MarketPrice { app_id, hash_name, result });
        });
    }

    fn sell_item(&self, app_id: AppId, context_id: u64, asset_id: u64, amount: u64, receive: u64, sink: &Sink) {
        self.with_web(sink, move |web, sink| async move {
            let result = match web {
                Ok(w) => crate::market::sell(&w, app_id, context_id, asset_id, amount, receive).await,
                Err(e) => Err(e),
            };
            sink(Event::ItemListed { asset_id, result });
        });
    }

    fn my_listings(&self, sink: &Sink) {
        self.with_web(sink, move |web, sink| async move {
            let result = match web {
                Ok(w) => crate::market::my_listings(&w).await,
                Err(e) => Err(e),
            };
            sink(Event::MyListings(result));
        });
    }

    fn load_notifications(&self, sink: &Sink) {
        tokio::spawn(Online::fetch_notifications(self.conn.clone(), sink.clone()));
    }

    async fn fetch_notifications(conn: Connection, sink: Sink) {
        let req = proto::webui::CSteamNotificationGetSteamNotificationsRequest { include_hidden: Some(false), include_read: Some(true), ..Default::default() };
        match conn.call::<_, proto::webui::CSteamNotificationGetSteamNotificationsResponse>("SteamNotification.GetSteamNotifications#1", &req).await {
            Ok(r) => {
                let mut items: Vec<model::Notification> = r.notifications.iter().map(crate::notify::convert).collect();
                items.sort_by_key(|n| std::cmp::Reverse(n.time));
                sink(Event::Notifications(model::Notifications {
                    unread: r.unread_count.unwrap_or_else(|| items.iter().filter(|n| !n.read).count() as u32),
                    items,
                    pending_gifts: r.pending_gift_count(),
                    pending_friends: r.pending_friend_count(),
                    confirmations: r.confirmation_count().max(0) as u32,
                }));
            }
            Err(e) => tracing::warn!("notifications: {e}"),
        }
    }

    fn mark_read(&self, ids: Vec<u64>, sink: &Sink) {
        let req = proto::webui::CSteamNotificationMarkNotificationsReadNotification {
            mark_all_read: Some(ids.is_empty()),
            notification_ids: ids,
            ..Default::default()
        };
        if let Err(e) = self.conn.notify_service("SteamNotification.MarkNotificationsRead#1", &req) {
            tracing::warn!("mark read: {e}");
        }
        // Reload once Steam has applied it, so the counts are right.
        let (st, sink) = (self.conn.clone(), sink.clone());
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(800)).await;
            Online::fetch_notifications(st, sink).await;
        });
    }

    fn support_tickets(&self, sink: &Sink) {
        self.with_web(sink, move |web, sink| async move {
            let result = match web {
                Ok(w) => match crate::market::page(&w, "https://help.steampowered.com/en/wizard/HelpRequests").await {
                    Ok(body) => {
                        Ok(crate::support::parse_tickets(&body))
                    }
                    Err(e) => Err(e),
                },
                Err(e) => Err(e),
            };
            sink(Event::SupportTickets(result));
        });
    }

    fn support_ticket(&self, id: String, url: String, sink: &Sink) {
        self.with_web(sink, move |web, sink| async move {
            let result = match web {
                Ok(w) => match validate_support_ticket_url(&url) {
                    Ok(valid) => crate::market::page(&w, valid.as_str()).await.map(|b| crate::support::parse_messages(&b)),
                    Err(e) => Err(e),
                },
                Err(e) => Err(e),
            };
            sink(Event::SupportTicket { id, result });
        });
    }

    fn cancel_listing(&self, listing_id: u64, sink: &Sink) {
        self.with_web(sink, move |web, sink| async move {
            let result = match web {
                Ok(w) => crate::market::cancel_listing(&w, listing_id).await,
                Err(e) => Err(e),
            };
            sink(Event::ListingCancelled { listing_id, result });
        });
    }

    fn cancel_buy_order(&self, order_id: u64, sink: &Sink) {
        self.with_web(sink, move |web, sink| async move {
            let result = match web {
                Ok(w) => crate::market::cancel_buy_order(&w, order_id).await,
                Err(e) => Err(e),
            };
            sink(Event::BuyOrderCancelled { order_id, result });
        });
    }

    fn load_achievement_progress(&self, app_ids: Vec<AppId>, sink: &Sink) {
        let (conn, sink, me) = (self.conn.clone(), sink.clone(), self.me);
        tokio::spawn(async move {
            let req = CPlayerGetAchievementsProgressRequest { steamid: Some(me), language: Some("english".into()), appids: app_ids, ..Default::default() };
            let answer = conn.call::<_, CPlayerGetAchievementsProgressResponse>("Player.GetAchievementsProgress#1", &req).await;
            let result = answer.map(|r| r.achievement_progress.iter().map(|a| (a.appid() as AppId, a.unlocked(), a.total())).collect()).map_err(|e| {
                tracing::debug!("achievement progress: {e}");
                e.to_string()
            });
            sink(Event::AchievementProgress { steam_id: me, result });
        });
    }

    /// What a game's page shows, as far as it isn't fresh any more.
    fn load_game_page(&mut self, app_id: AppId, language: String, sink: &Sink) {
        use crate::game_page::{self as page, Block, Part};
        if self.pages_language != language {
            self.pages.clear();
            self.pages_language = language.clone();
        }
        if self.pages.first(app_id) {
            page::send_saved(self.me, app_id, sink);
        }
        let (conn, me) = (self.conn.clone(), self.me);
        // On this computer: also without a connection.
        let root = self.steam_root.clone().unwrap_or_default();
        self.page_block(app_id, Block::Screenshots, sink, async move {
            let shots = tokio::task::spawn_blocking(move || crate::ingame::list_screenshots(&root, model::account_id(me), app_id));
            shots.await.map(Part::Screenshots).map_err(|e| e.to_string())
        });
        if self.link != Link::Online {
            return;
        }
        if self.pages.due(app_id, Block::Achievements, std::time::Instant::now()) {
            self.load_achievements(app_id, language.clone(), None, sink);
        }
        self.load_friends_of_game(app_id, sink);
        // Steam names the country and the wallet shortly after the sign-in.
        // Prices of another country would stay for an hour.
        if let Some(country) = self.store_country() {
            let lang = language.clone();
            self.page_block(app_id, Block::Dlc, sink, async move { page::dlc(&country, app_id, &lang).await });
        }
        let (c, refresh, cache, lang) = (conn.clone(), self.refresh_token.clone(), self.web.clone(), language.clone());
        self.page_block(app_id, Block::Badge, sink, async move {
            let web = crate::market::web(&c, me, &refresh, &cache).await?;
            page::badge(&web, app_id, &lang).await
        });
        self.page_block(app_id, Block::Activity, sink, async move { page::activity(&conn, app_id, &language, None).await.map(Part::Activity) });
    }

    fn load_friends_of_game(&self, app_id: AppId, sink: &Sink) {
        if self.link == Link::Online {
            let conn = self.conn.clone();
            self.page_block(app_id, crate::game_page::Block::Friends, sink, async move { crate::game_page::friends(&conn, app_id).await });
        }
    }

    /// Run `load` if this block of the page is due, and keep the answer.
    fn page_block(&self, app_id: AppId, block: crate::game_page::Block, sink: &Sink, load: impl Future<Output = Result<crate::game_page::Part, String>> + Send + 'static) {
        if !self.pages.due(app_id, block, std::time::Instant::now()) {
            return;
        }
        let (pages, sink, me) = (self.pages.clone(), sink.clone(), self.me);
        tokio::spawn(async move {
            match load.await {
                Ok(part) => {
                    crate::game_page::save(me, app_id, &part);
                    sink(Event::GamePage { steam_id: me, app_id, part });
                }
                Err(e) => {
                    tracing::info!("page of {app_id}, {block:?}: {e}");
                    pages.failed(app_id, block, std::time::Instant::now());
                }
            }
        });
    }

    fn load_achievements(&self, app_id: AppId, language: String, watch: Option<(u64, Vec<u32>)>, sink: &Sink) {
        let (conn, sink, me, pages) = (self.conn.clone(), sink.clone(), self.me, self.pages.clone());
        tokio::spawn(async move {
            let schema_request = CPlayerGetGameAchievementsRequest { appid: Some(app_id), language: Some(language), hash_only: Some(false) };
            let user_request = CPlayerGetUserAchievementsRequest { steamid: Some(me), appid: Some(app_id) };
            let get_schema = conn.call::<_, CPlayerGetGameAchievementsResponse>("Player.GetGameAchievements#1", &schema_request);
            let get_unlocks = async { unlock_times(conn.call("Player.GetUserAchievements#1", &user_request).await) };
            let is_new = |key: u32, time: u64| {
                watch.as_ref().is_some_and(|(since, seen)| time != 0 && time >= *since && !seen.contains(&key))
            };
            let (schema, unlocked) = if watch.is_some() {
                let Ok(unlocked) = get_unlocks.await else { return };
                if !unlocked.iter().any(|(&key, &time)| is_new(key, time)) {
                    return;
                }
                (get_schema.await, unlocked)
            } else {
                match tokio::join!(get_schema, get_unlocks) {
                    (schema, Ok(unlocked)) => (schema, unlocked),
                    // A game without achievements has none to unlock, whatever Steam says.
                    (Ok(schema), Err(_)) if schema.achievements.is_empty() => (Ok(schema), HashMap::new()),
                    (_, Err(e)) => (Err(e), HashMap::new()),
                }
            };
            let result: Result<Vec<model::Achievement>, String> = match schema {
                Err(_) if watch.is_some() => return,
                Err(e) => Err(e.to_string()),
                Ok(schema) => {
                    let image = |file: &str| if file.is_empty() { String::new() } else { format!("https://shared.akamai.steamstatic.com/community_assets/images/apps/{app_id}/{file}") };
                    let mut achievements = Vec::new();
                    let list = schema
                        .achievements
                        .iter()
                        .filter(|a| !a.archived())
                        .map(|a| {
                            let key = a.internal_key();
                            let achievement = model::Achievement {
                                name: a.localized_name().to_string(),
                                description: a.localized_desc().to_string(),
                                icon: image(a.icon()),
                                icon_gray: image(a.icon_gray()),
                                hidden: a.hidden(),
                                unlocked: unlocked.contains_key(&key),
                                unlock_time: unlocked.get(&key).copied().unwrap_or(0),
                                global_percent: a.player_percent_unlocked().parse().unwrap_or(0.0),
                            };
                            if is_new(key, achievement.unlock_time) {
                                achievements.push((key, achievement.clone()));
                            }
                            achievement
                        })
                        .collect();
                    if let Some((since, _)) = &watch {
                        achievements.sort_by_key(|(key, a)| (a.unlock_time, *key));
                        sink(Event::AchievementUnlocks { app_id, since: *since, achievements });
                    }
                    Ok(list)
                }
            };
            match &result {
                Ok(list) => crate::game_page::save_achievements(me, app_id, list),
                Err(_) => pages.failed(app_id, crate::game_page::Block::Achievements, std::time::Instant::now()),
            }
            sink(Event::Achievements { steam_id: me, app_id, result });
        });
    }

    fn load_player_games(&self, steam_id: SteamId, language: String, sink: &Sink) {
        let (conn, sink) = (self.conn.clone(), sink.clone());
        tokio::spawn(async move {
            let req = CPlayerGetOwnedGamesRequest {
                steamid: Some(steam_id),
                include_appinfo: Some(true),
                include_played_free_games: Some(true),
                language: Some(language),
                ..Default::default()
            };
            let game = |g: &c_player_get_owned_games_response::Game| model::PlayerGame {
                app_id: g.appid() as AppId,
                name: g.name().to_string(),
                playtime_minutes: g.playtime_forever().max(0) as u64,
                playtime_2weeks: g.playtime_2weeks().max(0) as u64,
                last_played: Some(g.rtime_last_played() as u64).filter(|t| *t > 0),
                icon: Some(g.img_icon_url().to_string()).filter(|s| !s.is_empty()),
            };
            let result = owned_games(&conn, &req).await.map(|games| games.iter().map(game).collect());
            sink(Event::PlayerGames { steam_id, result });
        });
    }

    fn load_history(&self, friend: SteamId, sink: &Sink) {
        let (conn, sink, me) = (self.conn.clone(), sink.clone(), self.me);
        tokio::spawn(async move {
            let r: Result<CFriendMessagesGetRecentMessagesResponse, _> = conn
                .call(
                    "FriendMessages.GetRecentMessages#1",
                    &CFriendMessagesGetRecentMessagesRequest {
                        steamid1: Some(me),
                        steamid2: Some(friend),
                        count: Some(50),
                        most_recent_conversation: Some(false),
                        // With markup, so invites keep their game and lobby.
                        bbcode_format: Some(true),
                        ..Default::default()
                    },
                )
                .await;
            match r {
                Ok(r) => {
                    let mut messages: Vec<model::ChatMessage> = r.messages.iter().map(|m| crate::chat::message_from_history(me, friend, m)).collect();
                    messages.sort_by_key(|m| (m.time, m.ordinal));
                    sink(Event::History { friend, messages });
                }
                Err(e) => tracing::warn!("chat history: {e}"),
            }
        });
    }

    /// What Steam Cloud needs for this game, if it uses the cloud and the
    /// player hasn't turned it off.
    fn cloud_target(&self, app_id: AppId, install_dir: &std::path::Path) -> Option<crate::cloud::Target> {
        if self.cloud_off.contains(&app_id) {
            return None;
        }
        self.cloud_target_any(app_id, install_dir)
    }

    fn cloud_target_any(&self, app_id: AppId, install_dir: &std::path::Path) -> Option<crate::cloud::Target> {
        let config = self.apps.get(&app_id)?.cloud.clone()?;
        let prefix_user = launch::proton_user_dir(self.apps.get(&app_id)?, install_dir);
        Some(crate::cloud::Target { app_id, steam_id: self.me, install_dir: install_dir.to_path_buf(), steam_root: self.steam_root.clone(), config: Some(config), cell_id: self.cell_id, prefix_user })
    }

    fn game_launch_mode(&self, app: &OwnedApp, dir: &std::path::Path, controller: u8) -> crate::LaunchMode {
        if self.link == Link::Online {
            launch::mode_for_launch(app, dir, controller)
        } else {
            // The headless host must sign in to Steam before it can serve a game.
            launch::mode_with_host(app, dir, controller, false)
        }
    }

    /// Give `errand` to Valve's programs. `busy`: a copy or a move works on the
    /// files of this game.
    fn hand_over(&self, errand: crate::Errand, busy: impl Fn(AppId) -> bool, sink: &Sink) {
        let install = if let crate::Errand::Install(app_id) = errand { Some(app_id) } else { None };
        if let Some(id) = install {
            // Steam and Aurora would write into the same folder.
            let why = if busy(id) || crate::tools::changing(id) == Some(crate::tools::UNINSTALLING) {
                Some("Wait for the file operation to finish first.")
            } else if self.is_downloading(id) {
                Some("Aurora is downloading this game. Let it finish, or remove it from the downloads first.")
            } else {
                None
            };
            if let Some(why) = why {
                sink(Event::HandOverFailed { errand, error: why.into() });
                return;
            }
            self.with_steam.lock().unwrap().entry(id).or_default().asking += 1;
        }
        let (sink, me, root, with_steam) = (sink.clone(), self.me, self.steam_root.clone(), self.with_steam.clone());
        tokio::spawn(async move {
            let run = errand.clone();
            let done = tokio::task::spawn_blocking(move || launch::run_errand(&run, me)).await.unwrap_or_else(|e| Err(e.to_string()));
            let handed = matches!(done, Ok(None));
            match done {
                Ok(None) => {}
                Ok(Some(url)) => sink(Event::WebLink(url)),
                Err(error) => sink(Event::HandOverFailed { errand, error }),
            }
            if let Some(app_id) = install
                && asked_steam(&with_steam, app_id, handed)
            {
                let works = || pause_for_steam(&with_steam, app_id, &sink);
                let done = steam_installs(app_id, || libraries(root.as_deref()), launch::steam_running, works, Duration::from_secs(5)).await;
                let ours = with_steam.lock().unwrap().remove(&app_id).is_some_and(|w| w.ours());
                // The end of Aurora's own download is told by itself.
                if done && !ours {
                    sink(Event::DownloadFinished { app_id, result: Ok(String::new()) });
                }
            }
        });
    }

    /// The official client was asked to install this game, and has not answered
    /// or works on it. When it was told not to, there is no record of the game.
    fn left_to_steam(&self, app_id: AppId) -> bool {
        let asking = self.with_steam.lock().unwrap().get(&app_id).map(|w| w.asking > 0);
        asking.is_some_and(|yes| yes || has_installed(&libraries(self.steam_root.as_deref()), app_id) == Some(false))
    }

    /// Whether the limits of the account stand against `cmd`. Whoever asked for
    /// it is told.
    fn refused(&self, cmd: &Command, sink: &Sink) -> bool {
        let Some((why, tell)) = self.limits.refuses(cmd, self.limits.clock()) else { return false };
        // Proton and the runtimes are no games.
        if let (Command::Install(req), model::parental::Blocked::App(_)) = (cmd, why)
            && (self.tools.iter().any(|t| t.app_id == req.app_id) || self.apps.get(&req.app_id).is_some_and(crate::tools::is_tool))
        {
            return false;
        }
        tracing::debug!("not carried out, {why:?}");
        if tell {
            sink(Event::ParentalBlocked(why));
        }
        true
    }

    /// The part of the library that is allowed.
    fn show_apps(&self, sink: &Sink) {
        sink(Event::Apps(self.apps.values().filter(|a| !crate::parental::hides(self.limits.now(), a)).cloned().collect()));
    }

    /// Steam has told the settings, maybe the same ones again.
    fn limits_sent(&mut self, settings: &[u8], sink: &Sink) {
        let before = self.limits.now().clone();
        self.limits.set(settings);
        if *self.limits.now() != before {
            self.limits_changed(sink);
        }
    }

    /// Other limits apply now.
    fn limits_changed(&mut self, sink: &Sink) {
        self.limits.tell_others(self.limits.clock());
        *self.kept_out.lock().unwrap() = self.limits.now().no_community().to_vec();
        sink(Event::Parental(self.limits.now().clone()));
        self.show_apps(sink);
        if self.limits.now().locked() {
            // What the PIN has opened on Steam's website closes.
            self.web = Default::default();
        }
        // The helpers have the cookies and the limits from before.
        self.web_window = Default::default();
        self.web_views.renew();
        self.again.extend(self.limits.again());
    }

    fn read_limits(&self) {
        let (conn, tx) = (self.conn.clone(), self.limits_tx.clone());
        tokio::spawn(async move { tx.send(Limits::Settings(crate::parental::fetch(&conn).await)) });
    }

    fn unlock(&mut self, pin: model::Secret, sink: &Sink) {
        use model::parental::BadPin;
        let known = match self.limits.unlock(&pin) {
            Ok(known) => known,
            Err(why) => return sink(Event::ParentalUnlocked(Err(why))),
        };
        let online = self.link == Link::Online;
        let session_id = crate::market::new_session_id();
        let (told, token) = tokio::sync::watch::channel(None);
        if known {
            if online {
                // The website waits for Steam's answer: a page that opens before it would
                // still be in Family View.
                self.web = crate::market::Cache::opened(session_id.clone(), token);
            }
            self.limits_changed(sink);
            sink(Event::ParentalUnlocked(Ok(())));
        } else if !online {
            sink(Event::ParentalUnlocked(Err(BadPin::Offline)));
        }
        if !online {
            return;
        }
        let (conn, tx) = (self.conn.clone(), self.limits_tx.clone());
        tokio::spawn(async move {
            match crate::parental::token(&conn, &pin, &session_id).await {
                Ok(token) if known => _ = told.send(Some(token)),
                Err(code) if known => tracing::warn!("Steam's website stays in Family View ({code})"),
                token => _ = tx.send(Limits::Pin { session_id, token }),
            }
        });
    }

    fn limits_told(&mut self, limits: Limits, sink: &Sink) {
        match limits {
            Limits::Settings(Ok(settings)) => self.limits_sent(&settings, sink),
            Limits::Settings(Err(e)) => {
                tracing::warn!("the limits of the account: {e}");
                sink(Event::Parental(self.limits.now().clone()));
            }
            Limits::Pin { session_id, token: Ok(token) } => {
                self.limits.opened();
                self.web = crate::market::Cache::opened(session_id, tokio::sync::watch::channel(Some(token)).1);
                self.limits_changed(sink);
                sink(Event::ParentalUnlocked(Ok(())));
            }
            Limits::Pin { token: Err(code), .. } => {
                // 0 is no answer at all, which says nothing about the PIN.
                let why = if code == 0 { model::parental::BadPin::Offline } else { self.limits.wrong() };
                sink(Event::ParentalUnlocked(Err(why)));
            }
            Limits::NotSent(minutes) => self.limits.not_sent(minutes),
        }
    }

    fn stop_game(&self, app_id: AppId, sink: &Sink) {
        if let Some(flag) = self.stop_flags.get(&app_id) {
            flag.store(true, std::sync::atomic::Ordering::Release);
        }
        if let Some(stop) = self.starts.get(&app_id).and_then(std::sync::Weak::upgrade)
            && !stop.swap(true, std::sync::atomic::Ordering::Relaxed)
        {
            // The call of the moment may still take a while.
            sink(Event::LaunchCancelled { app_id });
        }
        if let Some(dir) = self.official.get(&app_id).cloned() {
            tokio::task::spawn_blocking(move || launch::kill_in_folder(&dir));
        } else if let Some(pid) = self.running.get(&app_id).copied() {
            tokio::task::spawn_blocking(move || launch::kill_tree(pid));
        }
    }

    /// Once a minute: the time of the games that run, and what ends with it.
    /// shortcut: while Aurora is closed nothing counts and nothing ends. A game that goes
    /// on is found again at the next start, without the minutes in between.
    fn count_minute(&mut self, sink: &Sink) {
        if !self.limits.now().enabled() {
            return;
        }
        let clock = self.limits.clock();
        let others = crate::parental::others();
        // This reads `/proc` for about a tenth of a second for each, which are seldom any.
        self.limited_open.retain(|(app_id, dir)| {
            let runs = launch::in_use(dir);
            if !runs {
                offline::note_limited_open(self.me, *app_id, None);
            }
            runs
        });
        // Valve's own programs count the time of the games that they run.
        let games = self.playing.iter().map(|(id, _)| *id).chain(self.limited_open.iter().map(|(id, _)| *id));
        let games: Vec<_> = games.filter(|id| self.limits.now().counts(*id)).collect();
        let tick = self.limits.tick(clock, !games.is_empty() || !others.is_empty());
        if tick.changed {
            self.limits_changed(sink);
        }
        if let Some((day, minutes)) = tick.report.filter(|_| self.link == Link::Online) {
            self.limits.sent();
            let (conn, me, tx) = (self.conn.clone(), self.me, self.limits_tx.clone());
            tokio::spawn(async move {
                if let Err(e) = crate::parental::report(&conn, me, (day, minutes)).await {
                    tracing::warn!("the minutes of today didn't get to Steam: {e}");
                    let _ = tx.send(Limits::NotSent((day, minutes)));
                }
            });
        }
        sink(Event::PlaytimeLeft(tick.left));
        if let Some(why) = tick.over {
            // A game that takes its time to close is told again, the player isn't.
            if tick.ended {
                tracing::info!("no time left to play ({why:?}), closing the games");
                // What isn't Steam's has no number.
                sink(Event::ParentalBlocked(model::parental::Blocked::Time(games.first().copied().unwrap_or(0), why)));
            }
            for (_, dir) in self.limited_open.iter().filter(|(id, _)| games.contains(id)).cloned() {
                tokio::task::spawn_blocking(move || launch::kill_in_folder(&dir));
            }
            games.into_iter().for_each(|id| self.stop_game(id, sink));
            for pid in others {
                tokio::task::spawn_blocking(move || launch::kill_tree(pid));
            }
        }
        self.limits.tell_others(clock);
    }

    fn launch_or_give_up(&mut self, app_id: AppId, dir: &std::path::Path, args: &crate::LaunchArgs, sink: &Sink, exit_tx: &mpsc::UnboundedSender<(AppId, Option<std::path::PathBuf>)>) {
        // The wait for saves and shaders can be long, and the time over since.
        match self.limits.refuses_game(app_id, self.limits.clock()) {
            Some(why) => sink(Event::ParentalBlocked(why)),
            None => _ = self.launch(app_id, dir, args, sink, exit_tx),
        }
        self.launch_given_up(app_id, sink);
    }

    /// If the game doesn't run now, although Steam Cloud was told that it
    /// would, its saves are settled as after a game.
    fn launch_given_up(&self, app_id: AppId, sink: &Sink) {
        if self.running.contains_key(&app_id) {
            return;
        }
        if let Some((_, dir)) = offline::cloud_open(self.me).into_iter().find(|(open, _)| *open == app_id) {
            self.settle_saves(app_id, &dir, sink);
        }
    }

    /// The saves of a game that has closed go up now, or once there is a
    /// connection.
    fn settle_saves(&self, app_id: AppId, dir: &std::path::Path, sink: &Sink) {
        match self.cloud_target(app_id, dir) {
            Some(target) if self.link == Link::Online => self.upload_saves(app_id, target, sink, false),
            Some(_) => {
                offline::add_cloud_pending(self.me, app_id, dir);
                offline::remove_cloud_open(self.me, app_id);
                self.send_offline_lists(sink);
            }
            None => {
                offline::remove_cloud_open(self.me, app_id);
            }
        }
    }

    fn launch(
        &mut self,
        app_id: AppId,
        dir: &std::path::Path,
        args: &crate::LaunchArgs,
        sink: &Sink,
        exit_tx: &mpsc::UnboundedSender<(AppId, Option<std::path::PathBuf>)>,
    ) -> Result<(), Error> {
        if let Err(e) = launch::safe_connect_args(&args.connect) {
            sink(Event::Error(e));
            return Ok(());
        }
        let Some(app) = self.apps.get(&app_id) else {
            sink(Event::Error(missing_app_message(self.apps_fresh || self.link == Link::Offline).into()));
            return Ok(());
        };
        if self.running.contains_key(&app_id) {
            if self.join_running(app_id, args.friend, &args.connect) {
                // Nothing starts: a window that waits for the game closes.
                sink(Event::LaunchCancelled { app_id });
            } else {
                sink(Event::Error(format!("{} is already running", app.name)));
            }
            return Ok(());
        }
        let mode = self.game_launch_mode(app, dir, args.controller);
        // The available Steam route can change during shader compilation.
        if launch::needs_anti_cheat_warning(app, dir, &mode) {
            sink(Event::AntiCheatWarning { app_id, install_dir: dir.to_path_buf(), args: args.clone(), skip_cloud: true });
            return Ok(());
        }
        tracing::info!("{} starts as {mode:?}", app.name);
        sink(Event::LaunchMode { app_id, mode: mode.clone() });
        sink(Event::GameLaunching { app_id });
        // If an earlier run left the game behind, this one settles its saves.
        self.leftover.retain(|(app, _)| *app != app_id);
        if mode.uses_aurora_cloud() {
            if self.cloud_target(app_id, dir).is_some() {
                // After a question that ended in "play without a sync", Steam
                // hasn't noted this start.
                if self.link == Link::Online && !offline::cloud_open(self.me).iter().any(|(open, _)| *open == app_id) {
                    let conn = self.conn.clone();
                    tokio::spawn(async move { crate::cloud_game::unsynced(&conn, app_id).await });
                }
                // Kept on disk, in case Aurora ends before the game does.
                offline::add_cloud_open(self.me, app_id, dir);
            }
        } else if offline::remove_cloud_open(self.me, app_id) {
            crate::cloud_game::hand_over(&self.conn, app_id);
        }
        let stop_flag = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        match mode {
            crate::LaunchMode::OfficialSteam { .. } => {
                // The official client runs it; we only follow along. No
                // GamesPlayed from us (Steam sends its own) and no cloud sync.
                self.running.insert(app_id, 0);
                self.stop_flags.insert(app_id, stop_flag);
                self.official.insert(app_id, dir.to_path_buf());
                let (tx, sink, args, me, offline) = (exit_tx.clone(), sink.clone(), args.clone(), self.me, self.link != Link::Online);
                tokio::task::spawn_blocking(move || {
                    let started = || sink(Event::GameStarted { app_id });
                    if let Err(e) = launch::run_through_steam(app_id, &args, me, offline, started) {
                        sink(Event::Error(e));
                    }
                    let _ = tx.send((app_id, None));
                });
                return Ok(());
            }
            crate::LaunchMode::HeadlessHost { .. } => {
                // The user's own Steam engine, headless, signs in on a second
                // CM session and reports ClientGamesPlayed itself once the game
                // connects via Steamworks. Do NOT call games_played() on
                // Aurora's CM connection here — Steam enforces single-session
                // gaming and will kick Aurora with EResult::LoggedInElsewhere
                // ("Logged in from another location") as soon as the game
                // initializes Steamworks (#139). It needs the live refresh token.
                let app = app.clone();
                let (account, token, me, persona) = (self.account.clone(), self.refresh_token.clone(), self.me, self.persona_state);
                self.running.insert(app_id, 0);
                self.stop_flags.insert(app_id, stop_flag.clone());
                self.official.insert(app_id, dir.to_path_buf());
                #[cfg(not(windows))]
                let overlay = if launch::app_overlay_enabled(app_id) {
                    self.ipc.overlay_port().map(|port| {
                        let tok = self.ipc.register_overlay(app_id);
                        self.launch_tokens.insert(app_id, tok.clone());
                        (port, tok)
                    })
                } else {
                    None
                };
                #[cfg(windows)]
                let overlay: Option<(u16, String)> = None;
                let needs_vpad = launch::needs_aurora_input_route(app_id, args.controller);
                let ctrl_override = crate::pads::effective_controller_override(app_id, args.controller);
                let include_xbox = ctrl_override == 1
                    || crate::input_config::app_binding(app_id) != crate::input_config::BindingChoice::Auto;
                let vpad_started = if needs_vpad {
                    if crate::pads::start_virtual_pads(include_xbox) {
                        self.vpad_users.insert(app_id, include_xbox);
                        tracing::info!(
                            "controllers: HeadlessHost launch for {} using {} virtual Xbox 360 pad",
                            app.name,
                            crate::pads::virtual_pad_backend()
                        );
                        true
                    } else {
                        tracing::warn!(
                            "controllers: HeadlessHost launch for {} needs controller translation, but {} is unavailable ({})",
                            app.name,
                            crate::pads::virtual_pad_backend(),
                            crate::pads::virtual_pad_hint()
                        );
                        false
                    }
                } else {
                    false
                };
                if vpad_started {
                    self.run_layout_outside(app_id, dir, sink);
                }
                sink(Event::ControllerLayoutRoute { app_id, enabled: vpad_started && cfg!(target_os = "linux") });
                let (tx, sink, args, dir2) = (exit_tx.clone(), sink.clone(), args.clone(), dir.to_path_buf());
                tokio::task::spawn_blocking(move || {
                    let started = || sink(Event::GameStarted { app_id });
                    let ov = overlay.as_ref().map(|(p, t)| (*p, t.as_str()));
                    let overlay_sink = sink.clone();
                    let profile = move |target: SteamId| overlay_sink(Event::GameOverlay { app_id, dialog: "user:steamid".into(), target: target.to_string() });
                    let cloud_dir = match launch::run_through_host_cancellable(&app, &dir2, &args, &account, &token, me, persona, ov, vpad_started, Some(&stop_flag), started, profile) {
                        Ok(()) => Some(dir2),
                        Err(e) => {
                            sink(Event::Error(e));
                            None
                        }
                    };
                    let _ = tx.send((app_id, cloud_dir));
                });
                return Ok(());
            }
            crate::LaunchMode::Aurora => {
                let token = self.ipc.register(app_id);
                let is64 = launch::exe_is_64bit(app, dir);
                let dll64 = launch::steamclient_dll(true);
                let dll32 = launch::steamclient_dll(false);
                let primary_ok = match is64 {
                    Some(true) => dll64.is_some(),
                    Some(false) => dll32.is_some(),
                    None => dll64.is_some() || dll32.is_some(),
                };
                let account_id = model::account_id(self.me);
                let swapped = if primary_ok {
                    launch::swap_begin_both(&token, dll64.as_deref(), dll32.as_deref(), account_id)
                } else {
                    Err("steamclient DLL missing".to_string())
                };
                let ctrl_override = crate::pads::effective_controller_override(app_id, args.controller);
                let input_decision = crate::pads::resolve_steam_input(ctrl_override, &crate::pads::settings().families);
                let pads = (swapped.is_ok() && input_decision.enabled && input_decision.use_shm_bridge)
                    .then(crate::pads::start)
                    .flatten();
                #[cfg(not(windows))]
                let (vpad_started, vpad_include_xbox) = {
                    let include_xbox = ctrl_override == 1
                        || crate::input_config::app_binding(app_id) != crate::input_config::BindingChoice::Auto;
                    let ok = swapped.is_ok()
                        && input_decision.enabled
                        && launch::needs_aurora_input_route(app_id, args.controller)
                        && crate::pads::start_virtual_pads(include_xbox);
                    (ok, include_xbox)
                };
                #[cfg(windows)]
                let (vpad_started, vpad_include_xbox) = (false, false);
                #[cfg(target_os = "linux")]
                let overlay = if launch::app_overlay_enabled(app_id) {
                    self.ipc.overlay_port().map(|port| (port, token.clone()))
                } else {
                    None
                };
                #[cfg(not(target_os = "linux"))]
                let overlay: Option<(u16, String)> = None;
                let started = swapped.and_then(|_| {
                    let ov = overlay.as_ref().map(|(p, t)| (*p, t.as_str()));
                    launch::spawn_with_steamclient(app, dir, args, &self.ipc.env_value(&token), &self.account, pads.as_deref(), ov, vpad_started)
                });
                if started.is_err() {
                    if pads.is_some() {
                        crate::pads::stop();
                    }
                    if vpad_started {
                        crate::pads::stop_virtual_pads(vpad_include_xbox);
                    }
                }
                match started {
                    Ok(child) => {
                        if pads.is_some() {
                            self.pad_users.insert(app_id);
                        }
                        if vpad_started {
                            self.vpad_users.insert(app_id, vpad_include_xbox);
                        }
                        self.launch_tokens.insert(app_id, token.clone());
                        if input_decision.enabled {
                            self.launch_layouts.insert(app_id, Default::default());
                        }
                        sink(Event::ControllerLayoutRoute { app_id, enabled: input_decision.enabled });
                        // A game that never loads the DLL mustn't keep it in the registry.
                        tokio::spawn(async move {
                            tokio::time::sleep(Duration::from_secs(300)).await;
                            launch::swap_loaded(&token);
                        });
                        self.track(app_id, dir, child, sink, exit_tx)?;
                    }
                    Err(e) => {
                        launch::swap_exited(&token);
                        self.ipc.forget(&token);
                        sink(Event::Error(e));
                    }
                }
            }
            crate::LaunchMode::NoSteam { .. } => {
                #[cfg(target_os = "linux")]
                let overlay = if launch::app_overlay_enabled(app_id) {
                    self.ipc.overlay_port().map(|port| {
                        let tok = self.ipc.register_overlay(app_id);
                        (port, tok)
                    })
                } else {
                    None
                };
                #[cfg(not(target_os = "linux"))]
                let overlay: Option<(u16, String)> = None;
                let ov = overlay.as_ref().map(|(p, t)| (*p, t.as_str()));
                match launch::spawn(app, dir, args, ov) {
                    Ok(child) => {
                        if let Some((_, tok)) = overlay {
                            self.launch_tokens.insert(app_id, tok);
                        }
                        self.track(app_id, dir, child, sink, exit_tx)?;
                    }
                    Err(e) => {
                        if let Some((_, tok)) = overlay {
                            self.ipc.forget(&tok);
                        }
                        sink(Event::Error(e));
                    }
                }
            }
        }
        Ok(())
    }

    /// A game we started ourselves: we're the one "playing" it.
    fn track(&mut self, app_id: AppId, dir: &std::path::Path, child: std::process::Child, sink: &Sink, exit_tx: &mpsc::UnboundedSender<(AppId, Option<std::path::PathBuf>)>) -> Result<(), Error> {
        let stop_flag = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let pid = child.id();
        self.running.insert(app_id, pid);
        self.stop_flags.insert(app_id, stop_flag.clone());
        self.launched_dirs.insert(app_id, dir.to_path_buf());
        self.add_playing(app_id, pid);
        if self.limits.now().enabled() {
            offline::note_limited_open(self.me, app_id, Some(dir));
        }
        if self.link == Link::Online {
            if !self.playing_blocked {
                let _ = games_played(&self.conn, self.me, &self.playing);
            }
        } else {
            // Steam won't see this; keep the time here.
            self.unconnected_play.insert(app_id, (unix_now(), self.link == Link::Offline));
        }
        sink(Event::GameStarted { app_id });
        let tx = exit_tx.clone();
        let dir_owned = dir.to_path_buf();
        tokio::task::spawn_blocking(move || {
            let _ = tx.send((launch::wait_in_dir_cancellable(app_id, &dir_owned, child, Some(&stop_flag)), None));
        });
        Ok(())
    }

    /// Run the controller layout of a game that our steamclient is not in, and follow the player's choice while it runs.
    fn run_layout_outside(&self, app_id: AppId, dir: &std::path::Path, sink: &Sink) {
        crate::host_input::begin(app_id, dir);
        let (root, dir, account) = (self.steam_root.clone().unwrap_or_default(), dir.to_path_buf(), model::account_id(self.me));
        let conn = (self.link == Link::Online).then(|| self.conn.clone());
        let sink = sink.clone();
        tokio::spawn(async move {
            let mut known = None;
            while crate::host_input::plays(app_id) {
                if known != Some(crate::input_config::selection(app_id).0) {
                    let (revision, layout) = crate::input_config::chosen_layout(conn.as_ref(), app_id, account, &root, &dir).await;
                    known = Some(revision);
                    if crate::host_input::set_layout(app_id, &layout.text) {
                        tracing::info!(app_id, "controllers: the layout {} runs outside of the game", layout.source);
                        sink(Event::ControllerLayoutApplied { app_id, source: layout.source });
                    }
                }
                tokio::time::sleep(Duration::from_millis(500)).await;
            }
        });
    }

    /// A request from a game running with our steamclient DLL.
    fn ipc_call(&mut self, call: crate::ipc::Call, _sink: &Sink) {
        use crate::ipc::protocol::{Reply, Request};
        let crate::ipc::Call { app_id, token, pid, req, reply } = call;
        let (conn, me) = (self.conn.clone(), self.me);
        let mark_swap_loaded = |tok: String| {
            #[cfg(windows)]
            {
                // Keep our steamclient registered briefly after the first Hello
                // so a launcher that spawns the actual gameplay child process
                // (possibly of a different bitness) still loads Aurora's DLL.
                tokio::spawn(async move {
                    tokio::time::sleep(Duration::from_secs(15)).await;
                    launch::swap_loaded(&tok);
                });
            }
            #[cfg(not(windows))]
            launch::swap_loaded(&tok);
        };
        match req {
            Request::Hello if self.link != Link::Online => {
                tracing::info!("game {app_id} (pid {pid}) connected to Aurora's steamclient (offline)");
                mark_swap_loaded(token);
                let mut session = self.ipc_session(app_id);
                session.stats = offline::offline_view(&offline::load_stats(me, app_id));
                let _ = reply.send(Reply::Hello(Box::new(session)));
            }
            Request::UserStats { steam_id } if self.link != Link::Online => {
                let result = if steam_id == me { offline::offline_view(&offline::load_stats(me, app_id)).ok_or_else(|| "offline".to_string()) } else { Err("offline".into()) };
                let _ = reply.send(Reply::Stats { result });
            }
            Request::StoreStats { stats, crc, reset } if self.link != Link::Online => {
                // Like Steam offline: kept here, sent once back online.
                offline::store_offline(me, app_id, &stats, reset);
                tracing::info!("game {app_id} stored {} stat(s) while offline", stats.len());
                let _ = reply.send(Reply::Stored { eresult: eresult::OK, crc });
            }
            Request::Hello => {
                tracing::info!("game {app_id} (pid {pid}) connected to Aurora's steamclient");
                mark_swap_loaded(token);
                let session = self.ipc_session(app_id);
                let language = session.game_language.clone();
                tokio::spawn(async move {
                    let mut session = session;
                    let badges = async {
                        conn.call::<_, CPlayerGetGameBadgeLevelsResponse>("Player.GetGameBadgeLevels#1", &CPlayerGetGameBadgeLevelsRequest { appid: Some(0) })
                            .await
                            .ok()
                            .map(|r| r.player_level())
                    };
                    let (stats, level) = tokio::join!(crate::ipc::user_stats(&conn, app_id, me, &language), badges);
                    let mut cached = offline::load_stats(me, app_id);
                    match stats {
                        // Changes from an offline session not sent yet still count.
                        Ok(s) if !cached.pending.is_empty() || cached.reset => {
                            cached.stats = Some(s);
                            session.stats = offline::offline_view(&cached);
                        }
                        Ok(s) => {
                            offline::remember_stats(me, app_id, &s);
                            session.stats = Some(s);
                        }
                        Err(e) => {
                            tracing::info!("no stats for {app_id}: {e}");
                            session.stats = offline::offline_view(&cached);
                        }
                    }
                    session.level = level.unwrap_or(0);
                    let _ = reply.send(Reply::Hello(Box::new(session)));
                });
            }
            Request::UserStats { steam_id } => {
                let language = self.ipc_session(app_id).game_language;
                tokio::spawn(async move {
                    let result = crate::ipc::user_stats(&conn, app_id, steam_id, &language).await;
                    let _ = reply.send(Reply::Stats { result });
                });
            }
            Request::StoreStats { stats, crc, reset } => {
                tokio::spawn(async move {
                    let (mut eresult, crc) = crate::ipc::store_stats(&conn, app_id, me, &stats, crc, reset).await;
                    tracing::info!("game {app_id} stored {} stat(s): result {eresult}", stats.len());
                    if eresult == 3 {
                        // The connection is gone: keep them for later, like Steam.
                        offline::store_offline(me, app_id, &stats, reset);
                        eresult = net::eresult::OK;
                    }
                    let _ = reply.send(Reply::Stored { eresult, crc });
                });
            }
            Request::AchievementsUnlocked { unlocks } => {
                if self.running.contains_key(&app_id) && self.launch_tokens.get(&app_id) == Some(&token) {
                    emit_stored_achievements(_sink, app_id, unlocks);
                }
                let _ = reply.send(Reply::Ok);
            }
            Request::SteamDrm => {
                let _ = reply.send(Reply::Ok);
                // Its DRM is about to refuse to start: stop it and start it
                // again on Valve's engine (remembered for next time).
                if launch::mark_steam_drm(app_id) {
                    tracing::info!("game {app_id} carries Steam DRM: restarting it on Valve's engine");
                    self.drm_relaunch.insert(app_id);
                    let (pid, dir) = (self.running.get(&app_id).copied(), self.launched_dirs.get(&app_id).cloned());
                    tokio::task::spawn_blocking(move || {
                        if let Some(pid) = pid {
                            launch::kill_tree(pid);
                        }
                        if let Some(dir) = dir {
                            launch::kill_in_folder(&dir);
                        }
                    });
                }
            }
            Request::RichPresence { pairs } => {
                // "connect" is how friends join the game ("Invite to game").
                let connect = pairs.iter().find(|(k, _)| k.eq_ignore_ascii_case("connect")).map(|(_, v)| v.clone()).filter(|v| !v.is_empty());
                _sink(Event::GameConnect { app_id, connect });
                if pairs.is_empty() {
                    self.rich_presence.remove(&app_id);
                } else {
                    self.rich_presence.insert(app_id, pairs.clone());
                }
                if self.link == Link::Online && !self.playing_blocked {
                    let broadcast = rich_presence_broadcast_targets(&self.friends, &self.personas);
                    crate::ipc::rich_presence(&conn, app_id, &pairs, &broadcast);
                }
                let _ = reply.send(Reply::Ok);
            }
            Request::CurrentPlayers => {
                tokio::spawn(async move {
                    let count = crate::ipc::current_players(&conn, app_id).await;
                    let _ = reply.send(Reply::Players { count });
                });
            }
            Request::AuthTicket { identity } => {
                let auth = self.auth.clone();
                tokio::spawn(async move {
                    if !identity.is_empty() {
                        tracing::info!("game {app_id} wants a web API ticket for {identity}");
                    }
                    let r = match crate::ipc::auth_ticket(&conn, &auth, app_id, pid).await {
                        Ok((ticket, crc, seq)) => Reply::Ticket { ticket, crc, seq },
                        Err(message) => Reply::Err { message },
                    };
                    let _ = reply.send(r);
                });
            }
            Request::AuthTicketWait { seq } => {
                let auth = self.auth.clone();
                tokio::spawn(async move {
                    let ok = crate::ipc::wait_ack(&auth, seq).await;
                    let _ = reply.send(if ok { Reply::Ok } else { Reply::Err { message: "Steam didn't confirm the ticket".into() } });
                });
            }
            Request::CancelTicket { crc } => {
                crate::ipc::cancel_ticket(&conn, &self.auth, crc);
                let _ = reply.send(Reply::Ok);
            }
            Request::BeginAuth { steam_id, ticket } => {
                let auth = self.auth.clone();
                tokio::spawn(async move {
                    let (response, owner) = crate::ipc::begin_auth(&conn, &auth, app_id, pid, steam_id, &ticket).await;
                    let _ = reply.send(Reply::AuthResult { response, owner });
                });
            }
            Request::EndAuth { steam_id } => {
                crate::ipc::end_auth(&conn, &self.auth, app_id, steam_id);
                let _ = reply.send(Reply::Ok);
            }
            Request::Poll => {
                let _ = reply.send(Reply::Events { events: Vec::new() });
            }
            Request::LobbyCreate { kind, max_members } => {
                let name = self.my_name();
                let sink = _sink.clone();
                tokio::spawn(async move {
                    let (eresult, lobby) = crate::ipc::lobby_create(&conn, app_id, kind, max_members, &name).await;
                    tracing::info!("game {app_id} created lobby {lobby}: result {eresult}");
                    if eresult == eresult::OK {
                        crate::ipc::lobby_refresh(&conn, app_id, lobby);
                        sink(Event::GameLobby { app_id, lobby: Some(lobby) });
                    }
                    let _ = reply.send(Reply::LobbyCreated { eresult, lobby });
                });
            }
            Request::LobbyJoin { lobby } => {
                let name = self.my_name();
                let sink = _sink.clone();
                tokio::spawn(async move {
                    let id = lobby;
                    let (response, lobby) = crate::ipc::lobby_join(&conn, app_id, lobby, &name).await;
                    // EChatRoomEnterResponse 1 = success.
                    if response == 1 {
                        sink(Event::GameLobby { app_id, lobby: Some(id) });
                    }
                    let _ = reply.send(Reply::LobbyJoined { response, lobby });
                });
            }
            Request::LobbyLeave { lobby } => {
                _sink(Event::GameLobby { app_id, lobby: None });
                crate::ipc::lobby_leave(&conn, app_id, lobby);
                let _ = reply.send(Reply::Ok);
            }
            Request::LobbyList { filters, count } => {
                tokio::spawn(async move {
                    let lobbies = crate::ipc::lobby_list(&conn, app_id, &filters, count).await;
                    let _ = reply.send(Reply::LobbyList { lobbies });
                });
            }
            Request::LobbySetData { lobby, member, data, max_members, kind, flags } => {
                tokio::spawn(async move {
                    let eresult = crate::ipc::lobby_set_data(&conn, app_id, me, lobby, member, &data, max_members, kind, flags).await;
                    let _ = reply.send(Reply::Result { eresult });
                });
            }
            Request::LobbyRefresh { lobby } => {
                crate::ipc::lobby_refresh(&conn, app_id, lobby);
                let _ = reply.send(Reply::Ok);
            }
            Request::LobbyChat { lobby, data } => {
                crate::ipc::lobby_chat(&conn, app_id, lobby, 0, &data);
                let _ = reply.send(Reply::Ok);
            }
            Request::LobbySetOwner { lobby, owner } => {
                crate::ipc::lobby_set_owner(&conn, app_id, lobby, owner);
                let _ = reply.send(Reply::Ok);
            }
            Request::LobbyInvite { lobby, user } => {
                crate::ipc::lobby_invite(&conn, app_id, lobby, user);
                let _ = reply.send(Reply::Ok);
            }
            Request::Signal { to, data, lobby } => {
                crate::ipc::signal(&conn, app_id, me, to, &data, lobby);
                let _ = reply.send(Reply::Ok);
            }
            Request::LbFind { name, create, sort, display } => {
                tokio::spawn(async move {
                    let _ = reply.send(crate::ipc::lb_find(&conn, app_id, &name, create, sort, display).await);
                });
            }
            Request::LbEntries { lb, request, start, end, users } => {
                tokio::spawn(async move {
                    let _ = reply.send(crate::ipc::lb_entries(&conn, app_id, lb, request, start, end, &users).await);
                });
            }
            Request::LbUpload { lb, method, score, details } => {
                tokio::spawn(async move {
                    let _ = reply.send(crate::ipc::lb_upload(&conn, app_id, lb, method, score, &details).await);
                });
            }
            Request::GlobalPercentages => {
                tokio::spawn(async move {
                    let list = crate::ipc::global_percentages(&conn, app_id).await;
                    let _ = reply.send(Reply::Percentages { list });
                });
            }
            Request::Avatar { steam_id, size } => {
                // Default avatar for players we have no persona data for.
                let hash = self.personas.get(&steam_id).and_then(|p| p.avatar_hash.clone()).unwrap_or_else(|| "fef49e7fa7e1997310d705b2a6158ff8dc1cdfeb".into());
                tokio::spawn(async move {
                    let r = match crate::ipc::avatar(&hash, size).await {
                        Some((width, height, rgba)) => Reply::Image { width, height, rgba },
                        None => Reply::Err { message: "avatar unavailable".into() },
                    };
                    let _ = reply.send(r);
                });
            }
            Request::UgcQuery(q) => {
                tokio::spawn(async move {
                    let _ = reply.send(crate::game_ugc::query(&conn, app_id, &q).await);
                });
            }
            Request::UgcSubscribed => {
                let root = list_root(&self.steam_root);
                let dir = self.launched_dirs.get(&app_id).cloned().unwrap_or_default();
                tokio::spawn(async move {
                    let _ = reply.send(crate::game_ugc::subscribed(&conn, app_id, me, &root, &dir).await);
                });
            }
            Request::UgcSaveSubscriptions { items } => {
                let root = list_root(&self.steam_root);
                tokio::task::spawn_blocking(move || {
                    let _ = reply.send(crate::game_ugc::save_subscriptions(&root, app_id, me, items, launch::steam_or_host_running()));
                });
            }
            Request::UgcSubscribe { id, list, on } => {
                tokio::spawn(async move {
                    let _ = reply.send(Reply::Result { eresult: crate::game_ugc::subscribe(&conn, app_id, id, list, on).await });
                });
            }
            Request::UgcVote { id, up } => {
                tokio::spawn(async move {
                    let _ = reply.send(Reply::Result { eresult: crate::game_ugc::vote(&conn, id, up).await });
                });
            }
            Request::UgcGetVote { id } => {
                tokio::spawn(async move {
                    let _ = reply.send(crate::game_ugc::get_vote(&conn, id).await);
                });
            }
            Request::UgcCreateItem { consumer_app, file_type } => {
                tokio::spawn(async move {
                    let _ = reply.send(crate::game_ugc::create_item(&conn, app_id, consumer_app, file_type).await);
                });
            }
            Request::UgcUpdateItem(upd) => {
                let cell_id = self.cell_id;
                tokio::spawn(async move {
                    let _ = reply.send(crate::game_ugc::update_item(&conn, app_id, cell_id, &upd).await);
                });
            }
            Request::UgcDeleteItem { id } => {
                tokio::spawn(async move {
                    let _ = reply.send(Reply::Result { eresult: crate::game_ugc::delete_item(&conn, app_id, id).await });
                });
            }
            Request::Inventory(op) => {
                tokio::spawn(async move {
                    let _ = reply.send(crate::game_inventory::run(&conn, app_id, me, op).await);
                });
            }
            Request::ItemDefs => {
                let refresh = self.refresh_token.clone();
                let cache_dir = crate::store::config_dir().join("itemdefs");
                tokio::spawn(async move {
                    let _ = reply.send(crate::game_inventory::item_defs(&conn, app_id, me, &refresh, &cache_dir).await);
                });
            }
            Request::InputConfig | Request::InputLayout { .. } => {
                let Some(cache) = self.launch_layouts.get(&app_id).cloned()
                    .filter(|_| self.launch_tokens.get(&app_id) == Some(&token))
                else {
                    let _ = reply.send(Reply::InputConfig { bindings: String::new(), source: String::new() });
                    return;
                };
                let root = self.steam_root.clone()
                    .or_else(|| launch::reg_string("Software\\Valve\\Steam", "SteamPath").map(std::path::PathBuf::from))
                    .unwrap_or_default();
                let dir = self.launched_dirs.get(&app_id).cloned().unwrap_or_default();
                let online = self.link == Link::Online;
                tokio::spawn(async move {
                    let mut cache = cache.lock().await;
                    let now = crate::input_config::selection(app_id).0;
                    if !cache.current.as_ref().is_some_and(|(current, _)| *current == now) {
                        cache.current = Some(crate::input_config::chosen_layout(online.then_some(&conn), app_id, model::account_id(me), &root, &dir).await);
                    }
                    let (revision, layout) = cache.current.as_ref().unwrap();
                    let response = match req {
                        Request::InputConfig => Reply::InputConfig { bindings: layout.text.clone(), source: layout.source.clone() },
                        Request::InputLayout { known_revision } if known_revision == Some(*revision) => Reply::Ok,
                        _ => Reply::InputLayout { revision: *revision, bindings: layout.text.clone(), source: layout.source.clone() },
                    };
                    let _ = reply.send(response);
                });
            }
            Request::InputLayoutApplied { revision } => {
                if self.launch_tokens.get(&app_id) == Some(&token)
                    && let Some(mut cache) = self.launch_layouts.get(&app_id).and_then(|c| c.try_lock().ok())
                    && crate::input_config::selection(app_id).0 == revision
                    && let Some((_, layout)) = cache.current.as_ref().filter(|(current, _)| *current == revision)
                {
                    if cache.acknowledged != Some(revision) {
                        _sink(Event::ControllerLayoutApplied { app_id, source: layout.source.clone() });
                        cache.acknowledged = Some(revision);
                    }
                    let _ = reply.send(Reply::Ok);
                }
            }
            Request::Overlay { dialog, target } => {
                _sink(Event::GameOverlay { app_id, dialog, target });
                let _ = reply.send(Reply::Ok);
            }
            Request::GameInvite { friend, connect } => {
                // Official clients drop invite markup from other clients; a
                // steam://run link arrives as a normal, clickable message.
                self.send_message(friend, invite_link(app_id, &connect), _sink);
                let _ = reply.send(Reply::Ok);
            }
            Request::ServerList { filter, max } => {
                tokio::spawn(async move {
                    let _ = reply.send(crate::game_servers::list(&conn, app_id, &filter, max).await);
                });
            }
            Request::FavoriteServers { history } => {
                let root = self.steam_root.clone().unwrap_or_else(|| store::config_dir().join("steam"));
                let account_id = model::account_id(self.me);
                let lists = local::servers::load_lists(&root, account_id);
                let src = if history { &lists.history } else { &lists.favorites };
                let flag = if history { 2 } else { 1 };
                let servers = src
                    .iter()
                    .filter_map(|s| {
                        let (ip, port) = local::servers::parse_ipv4_port(&s.addr)?;
                        Some(crate::ipc::protocol::FavoriteServer {
                            app_id: s.app_id,
                            ip,
                            conn_port: port,
                            query_port: port,
                            flags: flag,
                            last_played: u32::try_from(s.last_played).unwrap_or(u32::MAX),
                        })
                    })
                    .collect();
                let _ = reply.send(Reply::FavoriteServers { servers });
            }
            Request::FavoriteServerAdd(srv) => {
                let root = self.steam_root.clone().unwrap_or_else(|| store::config_dir().join("steam"));
                let account_id = model::account_id(self.me);
                let port = if srv.query_port != 0 { srv.query_port } else { srv.conn_port };
                let addr = local::servers::format_ipv4_port(srv.ip, port);
                let entry = local::servers::SavedServer {
                    addr,
                    name: String::new(),
                    app_id: srv.app_id,
                    game_dir: String::new(),
                    last_played: u64::from(srv.last_played),
                };
                if srv.flags & 2 != 0 {
                    let _ = local::servers::record_history(&root, account_id, entry.clone());
                }
                if srv.flags & 1 != 0 || srv.flags == 0 {
                    let _ = local::servers::add_favorite(&root, account_id, entry);
                }
                let _ = reply.send(Reply::Ok);
            }
            Request::FavoriteServerRemove { app_id: _, ip, conn_port, query_port, flags } => {
                let root = self.steam_root.clone().unwrap_or_else(|| store::config_dir().join("steam"));
                let account_id = model::account_id(self.me);
                let q_addr = local::servers::format_ipv4_port(ip, query_port);
                let c_addr = local::servers::format_ipv4_port(ip, conn_port);
                let mut lists = local::servers::load_lists(&root, account_id);
                if flags & 1 != 0 || flags == 0 {
                    lists.favorites.retain(|s| s.addr != q_addr && s.addr != c_addr);
                }
                if flags & 2 != 0 {
                    lists.history.retain(|s| s.addr != q_addr && s.addr != c_addr);
                }
                let _ = local::servers::save_lists(&root, account_id, &lists);
                let _ = reply.send(Reply::Ok);
            }
            Request::FriendServers { app_id: filter_app } => {
                let servers = self
                    .personas
                    .values()
                    .filter(|p| filter_app == 0 || p.game_app_id == Some(filter_app))
                    .filter_map(|p| {
                        let srv = p.server.as_deref()?;
                        let (ip, port) = local::servers::parse_ipv4_port(srv)?;
                        Some(crate::ipc::protocol::GameServer {
                            ip,
                            query_port: port,
                            game_port: port,
                            app_id: p.game_app_id.unwrap_or(filter_app),
                            name: p.name.clone(),
                            ..Default::default()
                        })
                    })
                    .collect();
                let _ = reply.send(Reply::Servers { servers });
            }
            Request::PlayedWith { steam_id } => {
                let time = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_secs())
                    .unwrap_or(0);
                _sink(Event::CoplayRecorded { steam_id, app_id, time });
                let _ = reply.send(Reply::Ok);
            }
            Request::PromoItems => {
                tokio::spawn(async move {
                    let _ = reply.send(crate::game_inventory::promo_items(&conn, app_id, me).await);
                });
            }
            Request::UgcDownload { id } => {
                let dir = self.launched_dirs.get(&app_id).cloned().unwrap_or_default();
                let cell = self.download_cell.unwrap_or(self.cell_id);
                tokio::spawn(async move {
                    let _ = reply.send(crate::game_ugc::download(&conn, app_id, me, id, &dir, cell).await);
                });
            }
            Request::Http { method, url, headers, params, body, timeout_ms } => {
                tokio::spawn(async move {
                    let _ = reply.send(crate::ipc::http_request(method, &url, &headers, &params, body, timeout_ms).await);
                });
            }
            Request::EncryptedTicket { data } => {
                tokio::spawn(async move {
                    let r = match crate::ipc::encrypted_ticket(&conn, app_id, &data).await {
                        Ok(data) => Reply::Bytes { data },
                        Err(message) => Reply::Err { message },
                    };
                    let _ = reply.send(r);
                });
            }
            Request::NetworkingCert { public_key } => {
                tokio::spawn(async move {
                    let _ = reply.send(crate::ipc::networking_cert(&conn, app_id, &public_key).await);
                });
            }
            Request::Rendezvous { to, data } => {
                crate::ipc::rendezvous(&conn, app_id, me, to, &data);
                let _ = reply.send(Reply::Ok);
            }
        }
    }

    fn my_name(&self) -> String {
        self.personas.get(&self.me).map(|p| p.name.clone()).filter(|n| !n.is_empty()).unwrap_or_else(|| self.account.clone())
    }

    /// Who in the family plays the game, when that leaves no copy for you.
    fn no_copy_left(&self, app_id: AppId) -> Option<Vec<SteamId>> {
        shared_copy_in_use(self.family.known.lock().unwrap().as_ref()?, &self.family_running, app_id, self.me)
    }

    /// Hand a join to a game that runs, like Steam does. `false` when there is
    /// nothing to join or the game doesn't use our steamclient.
    fn join_running(&self, app_id: AppId, friend: SteamId, connect: &str) -> bool {
        use crate::ipc::protocol::GameEvent;
        if connect.trim().is_empty() || !self.ipc.running_apps().contains(&app_id) {
            return false;
        }
        let words: Vec<&str> = connect.split_whitespace().collect();
        let server = match words[..] {
            ["+connect", server] => Some((server, "")),
            ["+connect", server, "+password", password] => Some((server, password)),
            _ => None,
        };
        // The callback for a server has room for 63 bytes of each.
        let event = match server.filter(|(server, password)| friend == 0 && server.len() < 64 && password.len() < 64) {
            Some((server, password)) => GameEvent::ServerRequested { server: server.into(), password: password.into() },
            None => {
                // In a group chat anybody can invite. Steam names friends only.
                let friend = if self.friends.get(&friend) == Some(&Relationship::Friend) { friend } else { 0 };
                GameEvent::JoinRequested { lobby: lobby_of(connect), friend, connect: connect.into() }
            }
        };
        self.ipc.push(app_id, event);
        true
    }

    /// A friend as the game `app_id` sees them. Rich presence is shared between
    /// friends in the same game only, as Steam does it.
    fn game_friend(&self, app_id: AppId, id: SteamId, rel: Relationship) -> crate::ipc::protocol::Friend {
        let p = self.personas.get(&id);
        let game = p.and_then(|p| p.game_app_id).unwrap_or(0);
        let server: Option<std::net::SocketAddrV4> = p.and_then(|p| p.server.as_deref()?.parse().ok());
        let (query_port, rich) = self.friend_games.get(&id).cloned().unwrap_or_default();
        crate::ipc::protocol::Friend {
            steam_id: id,
            name: p.map(|p| p.name.clone()).unwrap_or_default(),
            state: p.map(|p| p.state.as_u32()).unwrap_or(0),
            relationship: relationship_code(rel),
            game,
            lobby: p.and_then(|p| p.lobby).unwrap_or(0),
            server_ip: server.map_or(0, |a| (*a.ip()).into()),
            server_port: server.map_or(0, |a| a.port()),
            query_port,
            rich: if game == app_id { rich } else { Vec::new() },
        }
    }

    /// What a game learns about the player at start-up.
    fn ipc_session(&self, app_id: AppId) -> crate::ipc::protocol::Session {
        use crate::ipc::protocol::Session;
        let install_dir = self.launched_dirs.get(&app_id).cloned().unwrap_or_default();
        let (language, beta, build_id) = crate::ipc::manifest_info(app_id, &install_dir);
        let ui_language = crate::ipc::steam_ui_language().unwrap_or_else(|| "english".into());
        let me = self.personas.get(&self.me);
        Session {
            app_id,
            steam_id: self.me,
            account: self.account.clone(),
            persona_name: me
                .map(|p| p.name.clone())
                .filter(|n| !n.is_empty())
                .or_else(|| store::find(&self.account).map(|a| a.persona_name).filter(|n| !n.is_empty()))
                .unwrap_or_else(|| self.account.clone()),
            country: self.country.clone(),
            game_language: language.unwrap_or_else(|| "english".into()),
            ui_language,
            level: 0,
            owned: self.apps.keys().copied().collect(),
            dlc: self.apps.values().filter(|a| a.parent == Some(app_id)).map(|a| (a.app_id, a.name.clone())).collect(),
            friends: self.friends.iter().map(|(id, rel)| self.game_friend(app_id, *id, *rel)).collect(),
            install_dir: install_dir.to_string_lossy().into_owned(),
            steam_root: self.steam_root.clone().unwrap_or_else(|| store::config_dir().join("steam")).to_string_lossy().into_owned(),
            build_id,
            beta,
            stats: None,
            offline: self.link != Link::Online,
        }
    }
}

/// Connection changes and the offline cache.
impl Online {
    fn set_link(&mut self, link: Link, sink: &Sink) {
        if self.link != link {
            self.link = link;
            sink(Event::Link(link));
        }
    }

    /// Stop using the connection: it dropped, or the player chose "Go offline".
    /// Games keep running; their time from now on is kept here.
    fn drop_connection(&mut self, sink: &Sink, offline_mode: bool) -> (mpsc::UnboundedSender<Packet>, net::connection::Events) {
        if self.cache_dirty {
            self.save_cache();
        }
        self.conn = Connection::closed();
        self.family_running.clear();
        self.voice.disconnected();
        // The next connection brings the licenses again.
        self.library_load.abort_all();
        self.generation += 1;
        self.probing = false;
        self.from_offline = false;
        self.playing_blocked = false;
        let now = unix_now();
        for app in self.running.keys() {
            if !self.official.contains_key(app) {
                self.unconnected_play.entry(*app).or_insert((now, offline_mode));
            }
        }
        // Downloads wait for the connection (Steam pauses them too).
        if let Some((_, p)) = &self.active {
            if !p.paused.swap(true, std::sync::atomic::Ordering::Relaxed) {
                self.auto_paused = true;
            }
        }
        self.set_link(if offline_mode { Link::Offline } else { Link::Reconnecting { attempt: 1, retry_in: backoff(1) } }, sink);
        quiet_events()
    }

    /// Signed in again on a new connection: same session for the UI.
    fn reconnected(&mut self, conn: Connection, info: Logon, sink: &Sink) {
        tracing::info!("reconnected to Steam");
        self.conn = conn;
        self.generation += 1;
        self.last_rx = std::time::Instant::now();
        self.probing = false;
        self.from_offline = false;
        self.playing_blocked = false;
        self.me = info.steam_id;
        self.cell_id = info.cell_id;
        self.auth = crate::ipc::Auth::new(info.public_ip);
        self.web = self.web.again();
        self.pages.clear();
        self.remote_pcs = crate::client_comm::Watch::new(info.instance);
        self.record_active_unconnected_play();
        let before = self.limits.now().clone();
        if self.limits.signed_in(info.parental.as_deref(), info.flags, info.time) {
            self.read_limits();
        }
        if *self.limits.now() != before {
            self.limits_changed(sink);
        }
        self.set_link(Link::Online, sink);
        sink(Event::LoggedIn { steam_id: self.me, account: self.account.clone() });
        self.connected(sink);
        if self.auto_paused {
            self.auto_paused = false;
            if let Some((_, p)) = &self.active {
                p.paused.store(false, std::sync::atomic::Ordering::Relaxed);
            }
        }
        self.flush_offline(sink);
        self.send_offline_lists(sink);
    }

    fn add_playing(&mut self, app_id: AppId, pid: u32) {
        if let Some(entry) = self.playing.iter_mut().find(|(id, _)| *id == app_id) {
            entry.1 = pid;
        } else {
            self.playing.push((app_id, pid));
        }
    }

    fn remove_playing(&mut self, app_id: AppId) -> bool {
        let before = self.playing.len();
        self.playing.retain(|&(id, _)| id != app_id);
        self.playing.len() != before
    }

    /// Report all Aurora-tracked playing games and re-upload their cached
    /// rich presence KV pairs when online and not blocked by another session.
    fn sync_playing_presence(&self) {
        if self.link != Link::Online || self.playing_blocked || self.playing.is_empty() {
            return;
        }
        let _ = games_played(&self.conn, self.me, &self.playing);
        let broadcast = rich_presence_broadcast_targets(&self.friends, &self.personas);
        for &(app_id, _) in &self.playing {
            if let Some(pairs) = self.rich_presence.get(&app_id).filter(|p| !p.is_empty()) {
                crate::ipc::rich_presence(&self.conn, app_id, pairs, &broadcast);
            }
        }
    }

    /// Whether somebody's voice call reaches you: a friend's does, unless you
    /// are invisible or busy.
    fn may_ring(&self, from: SteamId) -> bool {
        self.friends.get(&from) == Some(&Relationship::Friend) && !matches!(self.persona_state, PersonaState::Invisible | PersonaState::Busy)
    }

    /// What a fresh connection needs: our status, the game we're in, level,
    /// notifications and their places, private games. Steam sends licenses, friends and personas itself.
    fn connected(&self, sink: &Sink) {
        self.voice.set_connection(self.conn.clone(), self.me);
        let _ = set_persona(&self.conn, self.persona_state);
        self.sync_playing_presence();
        let (conn, sink2) = (self.conn.clone(), sink.clone());
        tokio::spawn(async move {
            let r: Result<CPlayerGetGameBadgeLevelsResponse, _> = conn.call("Player.GetGameBadgeLevels#1", &CPlayerGetGameBadgeLevelsRequest { appid: Some(0) }).await;
            if let Ok(r) = r {
                sink2(Event::Level(r.player_level()));
            }
        });
        self.load_notifications(sink);
        self.load_notify_prefs(None, sink);
        self.load_private_apps(None, sink);
        crate::chat_groups::load_my_groups(self.conn.clone(), self.me, self.active_groups.clone(), sink.clone());
    }

    fn leave_out_gone(&self, apps: &mut Vec<OwnedApp>) {
        let gone = self.gone.lock().unwrap();
        apps.retain(|a| !gone.contains(&a.app_id));
    }

    /// The library, from Steam or as it was saved.
    fn keep_apps(&mut self, apps: &[OwnedApp]) {
        self.apps = apps.iter().map(|a| (a.app_id, a.clone())).collect();
        local::know_apps(apps.iter().map(|a| (a.app_id, a.kind == "music")));
    }

    /// Offline mode: the library and friends as they were at the last sign-in.
    fn start_offline(&mut self, cache: offline::AccountCache, sink: &Sink) {
        tracing::info!("starting {} in offline mode ({} apps from {})", self.account, cache.apps.len(), cache.saved);
        self.keep_apps(&cache.apps);
        self.friends = cache.friends.iter().copied().collect();
        self.country = cache.country.clone();
        for mut p in cache.personas {
            // Nobody's status is known offline.
            p.state = PersonaState::Offline;
            p.game_app_id = None;
            p.game_name = None;
            p.rich_status = None;
            self.personas.insert(p.steam_id, p);
        }
        let saved = store::find(&self.account);
        let name = Some(cache.persona_name.clone()).filter(|n| !n.is_empty()).or_else(|| saved.as_ref().map(|a| a.persona_name.clone())).unwrap_or_else(|| self.account.clone());
        let avatar = cache.avatar_hash.clone().or_else(|| saved.and_then(|a| a.avatar_hash));
        self.personas.insert(self.me, Persona { steam_id: self.me, name: name.clone(), state: PersonaState::Offline, avatar_hash: avatar, ..Default::default() });
        sink(Event::Link(Link::Offline));
        sink(Event::LoggedIn { steam_id: self.me, account: self.account.clone() });
        sink(Event::AccountInfo { persona_name: name, country: cache.country });
        self.show_apps(sink);
        sink(Event::Friends(self.friends.iter().map(|(k, v)| (*k, *v)).collect()));
        sink(Event::Personas(self.personas.values().cloned().collect()));
    }

    /// Offline play time and waiting cloud uploads, for the UI.
    fn send_offline_lists(&self, sink: &Sink) {
        sink(Event::OfflinePlaytime(offline::playtime_totals(&offline::play_sessions(self.me))));
        sink(cloud_pending(self.me));
    }

    /// Write the offline cache (only from live data).
    fn save_cache(&mut self) {
        if self.link != Link::Online || self.apps.is_empty() {
            return;
        }
        self.cache_dirty = false;
        self.cache_saved = std::time::Instant::now();
        let saved = store::find(&self.account);
        let me = self.personas.get(&self.me);
        let cache = offline::AccountCache {
            steam_id: self.me,
            account: self.account.clone(),
            persona_name: me.map(|p| p.name.clone()).filter(|n| !n.is_empty()).or_else(|| saved.as_ref().map(|a| a.persona_name.clone())).unwrap_or_default(),
            avatar_hash: me.and_then(|p| p.avatar_hash.clone()).or_else(|| saved.and_then(|a| a.avatar_hash)),
            country: self.country.clone(),
            apps: self.apps.values().cloned().collect(),
            friends: self.friends.iter().map(|(k, v)| (*k, *v)).collect(),
            personas: self
                .friends
                .keys()
                .filter_map(|id| self.personas.get(id))
                .map(|p| Persona { steam_id: p.steam_id, name: p.name.clone(), avatar_hash: p.avatar_hash.clone(), last_logoff: p.last_logoff, ..Default::default() })
                .collect(),
            saved: unix_now(),
            limited: self.limits.now().enabled(),
        };
        tokio::task::spawn_blocking(move || offline::save_account(&cache));
    }

    /// Send a game's changed saves up; if that fails, try again once online.
    fn upload_saves(&self, app_id: AppId, target: crate::cloud::Target, sink: &Sink, retry: bool) {
        let lock = cloud_lock(app_id);
        let guard = lock.clone().try_lock_owned().ok();
        // A retry remains pending when busy. A newly finished game must upload
        // even when another task is already syncing an older version.
        if retry && guard.is_none() {
            return;
        }
        sink(Event::CloudSyncing { app_id, sends: true });
        let (conn, sink, me) = (self.conn.clone(), sink.clone(), self.me);
        tokio::spawn(async move {
            let waited = guard.is_none();
            let _guard = match guard { Some(guard) => guard, None => lock.lock_owned().await };
            if waited {
                // The report of the task before this one said that the sync is over.
                sink(Event::CloudSyncing { app_id, sends: true });
            }
            let dir = target.install_dir.clone();
            let report = crate::cloud_game::after(&conn, &target, crate::cloud::Mode::Upload, None).await;
            if crate::cloud_game::settled(&report) {
                offline::remove_cloud_pending(me, app_id);
            } else {
                // Not reachable, or the player must pick a side first.
                offline::add_cloud_pending(me, app_id, &dir);
            }
            offline::remove_cloud_open(me, app_id);
            sink(cloud_pending(me));
            sink(Event::CloudReport { report, held_launch: None });
        });
    }

    /// Upload the saves of games played while offline. Those of games that an
    /// earlier Aurora left running follow when these have closed.
    fn flush_cloud(&mut self, sink: &Sink, closed: &mpsc::UnboundedSender<Vec<(AppId, std::path::PathBuf)>>) {
        // Needs the cloud settings of the library (and where userdata is).
        if self.link != Link::Online || self.apps.is_empty() || self.steam_root.is_none() {
            return;
        }
        for (app_id, dir) in offline::cloud_pending(self.me) {
            if self.busy(app_id) || self.leftover.iter().any(|(left, _)| *left == app_id) {
                continue; // goes up when it closes
            }
            match self.cloud_target(app_id, &dir) {
                Some(t) => {
                    tracing::info!("uploading saves of {app_id} changed while offline");
                    self.upload_saves(app_id, t, sink, true);
                }
                // Cloud turned off for it, or no longer owned.
                None => {
                    offline::remove_cloud_pending(self.me, app_id);
                    offline::remove_cloud_open(self.me, app_id);
                }
            }
        }
        if !self.leftover.is_empty() && !std::mem::replace(&mut self.watching, true) {
            let (mut left, closed) = (self.leftover.clone(), closed.clone());
            tokio::spawn(async move {
                while !left.is_empty() && !closed.is_closed() {
                    let looked = tokio::task::spawn_blocking(move || left.into_iter().partition::<Vec<_>, _>(|(_, dir)| launch::in_use(dir))).await;
                    let Ok((running, over)) = looked else { return };
                    if !over.is_empty() {
                        let _ = closed.send(over);
                    }
                    left = running;
                    tokio::time::sleep(LEFTOVER_CHECK).await;
                }
            });
        }
    }

    /// [`Self::flush_cloud`] looks every [`LEFTOVER_CHECK`], which is long for
    /// somebody who waits. This also works offline: the saves are noted for later.
    fn look_at_left_games(&self, closed: &mpsc::UnboundedSender<Vec<(AppId, std::path::PathBuf)>>) {
        // Without the library nobody knows which saves a game has.
        if self.apps.is_empty() || self.steam_root.is_none() || self.leftover.is_empty() {
            return;
        }
        let (mut left, closed) = (self.leftover.clone(), closed.clone());
        tokio::task::spawn_blocking(move || {
            left.retain(|(_, dir)| !launch::in_use(dir));
            if !left.is_empty() {
                let _ = closed.send(left);
            }
        });
    }

    /// Games of [`Online::leftover`] have closed.
    fn settle_leftover(&mut self, games: Vec<(AppId, std::path::PathBuf)>, sink: &Sink, closed: &mpsc::UnboundedSender<Vec<(AppId, std::path::PathBuf)>>) {
        for (app_id, dir) in games {
            // A new start has taken its saves over.
            let Some(at) = self.leftover.iter().position(|(left, _)| *left == app_id) else { continue };
            if self.busy(app_id) || cloud_lock(app_id).try_lock().is_err() {
                // That start may still come to nothing, and a move takes the saves elsewhere.
                let closed = closed.clone();
                tokio::spawn(async move {
                    tokio::time::sleep(LEFTOVER_CHECK).await;
                    let _ = closed.send(vec![(app_id, dir)]);
                });
            } else {
                self.leftover.remove(at);
                let now = offline::cloud_open(self.me).into_iter().find(|(open, _)| *open == app_id);
                self.settle_saves(app_id, &now.map_or(dir, |(_, dir)| dir), sink);
            }
        }
    }

    /// Whether the game runs or is about to.
    fn busy(&self, app_id: AppId) -> bool {
        self.running.contains_key(&app_id)
            || self.preparing.contains(&app_id)
            || self.shader_jobs.contains_key(&app_id)
            || self.starts.get(&app_id).is_some_and(|stop| stop.strong_count() > 0)
    }

    /// Whether a game that an earlier Aurora started still runs. This reads
    /// `/proc` for about a tenth of a second, but only for such a game.
    fn left_running(&self, app_id: AppId) -> bool {
        self.leftover.iter().any(|(left, dir)| *left == app_id && launch::in_use(dir))
    }

    /// A start that waits for Steam Cloud, as the flag that calls it off.
    /// `None`: the game has one already.
    fn new_start(&mut self, app_id: AppId) -> Option<std::sync::Arc<std::sync::atomic::AtomicBool>> {
        let waits = self.starts.get(&app_id).and_then(std::sync::Weak::upgrade).is_some_and(|stop| !stop.load(std::sync::atomic::Ordering::Relaxed));
        let stop = (!waits).then(std::sync::Arc::default)?;
        self.starts.insert(app_id, std::sync::Arc::downgrade(&stop));
        Some(stop)
    }

    /// Flush any currently running offline/disconnected game sessions into
    /// `playtime.json` (used on reconnect, logout, and shutdown).
    fn record_active_unconnected_play(&mut self) {
        let now = unix_now();
        for (app_id, (start, offline_mode)) in std::mem::take(&mut self.unconnected_play) {
            offline::record_play(self.me, offline::PlaySession { app_id, start, seconds: now.saturating_sub(start), offline: offline_mode, reported: false });
        }
    }

    /// Back online: send play time and game stats recorded while offline.
    fn flush_offline(&self, sink: &Sink) {
        let (conn, sink, me) = (self.conn.clone(), sink.clone(), self.me);
        tokio::spawn(async move {
            let sessions = offline::play_sessions(me);
            if offline::SEND_TO_STEAM {
                if let Some((req, unsent)) = build_disconnected_playtime_request(me, &sessions) {
                    // What Steam's own client sends for time played while disconnected.
                    match conn.call::<_, CPlayerRecordDisconnectedPlaytimeResponse>("Player.RecordDisconnectedPlaytime#1", &req).await {
                        Ok(_) => {
                            tracing::info!("sent {} offline play session(s) to Steam", unsent.len());
                            offline::mark_reported(me, &unsent);
                        }
                        Err(e) => tracing::warn!("offline play time not sent: {e}"),
                    }
                    sink(Event::OfflinePlaytime(offline::playtime_totals(&offline::play_sessions(me))));
                }
            }
            if offline::SEND_TO_STEAM {
                for app_id in offline::stats_pending(me) {
                    send_offline_stats(&conn, me, app_id).await;
                }
            }
        });
    }
}

fn emit_stored_achievements(sink: &Sink, app_id: AppId, unlocks: Vec<crate::ipc::protocol::AchievementToast>) {
    let achievements: Vec<_> = unlocks.into_iter().filter_map(|a| {
        let name: String = a.title.chars().filter(|c| !c.is_control()).take(256).collect();
        if name.trim().is_empty() {
            return None;
        }
        let icon = a.icon.rsplit('/').next().filter(|s| !s.is_empty() && s.len() <= 80
            && s.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'-'))
            && !matches!(*s, "." | ".."))
            .map(|file| format!("https://shared.akamai.steamstatic.com/community_assets/images/apps/{app_id}/{file}"))
            .unwrap_or_default();
        Some(model::Achievement { name, icon, unlocked: true, ..Default::default() })
    }).collect();
    if !achievements.is_empty() {
        sink(Event::GameAchievementsUnlocked { app_id, achievements });
    }
}

/// Build a `Player.RecordDisconnectedPlaytime#1` request from unreported,
/// non-zero play sessions, returning `None` if nothing needs sending.
fn build_disconnected_playtime_request(
    me: SteamId,
    sessions: &[offline::PlaySession],
) -> Option<(CPlayerRecordDisconnectedPlaytimeRequest, Vec<offline::PlaySession>)> {
    let unsent: Vec<offline::PlaySession> = sessions.iter().filter(|s| !s.reported && s.seconds > 0).cloned().collect();
    if unsent.is_empty() {
        return None;
    }
    let owner = model::account_id(me);
    let req = CPlayerRecordDisconnectedPlaytimeRequest {
        play_sessions: unsent
            .iter()
            .map(|s| c_player_record_disconnected_playtime_request::PlayHistory {
                appid: Some(s.app_id),
                session_time_start: Some(s.start.min(u32::MAX as u64) as u32),
                seconds: Some(s.seconds.min(u32::MAX as u64) as u32),
                offline: Some(s.offline),
                owner: Some(owner),
            })
            .collect(),
    };
    Some((req, unsent))
}

/// Send stats and achievements a game stored while offline.
async fn send_offline_stats(conn: &Connection, me: SteamId, app_id: AppId) {
    let pending = offline::load_stats(me, app_id);
    if pending.pending.is_empty() && !pending.reset {
        return;
    }
    let current = match crate::ipc::user_stats(conn, app_id, me, "english").await {
        Ok(s) => s,
        Err(e) => return tracing::warn!("offline stats of {app_id} not sent: {e}"),
    };
    let values: Vec<(u32, u32)> = pending
        .pending
        .iter()
        .map(|(&id, &v)| match current.stats.iter().find(|s| s.id == id) {
            // Achievements unlocked elsewhere in the meantime stay unlocked.
            Some(s) if s.kind == 4 && !pending.reset => (id, v | s.value),
            _ => (id, v),
        })
        .collect();
    let (result, _) = crate::ipc::store_stats(conn, app_id, me, &values, current.crc, pending.reset).await;
    if result == eresult::OK {
        tracing::info!("sent {} stat(s) of {app_id} stored while offline", values.len());
        offline::stats_sent(me, app_id);
        if let Ok(fresh) = crate::ipc::user_stats(conn, app_id, me, "english").await {
            offline::remember_stats(me, app_id, &fresh);
        }
    } else {
        tracing::warn!("Steam didn't take the offline stats of {app_id}: result {result}");
    }
}


/// EFriendRelationship number.
fn relationship_code(r: Relationship) -> u32 {
    match r {
        Relationship::None => 0,
        Relationship::Blocked => 1,
        Relationship::RequestRecipient => 2,
        Relationship::Friend => 3,
        Relationship::RequestInitiator => 4,
        Relationship::Ignored => 5,
        Relationship::Other(v) => v,
    }
}

/// The answer with a product key: the app, a result, and the length of the
/// text that follows, which ends in a zero byte.
fn cd_key(body: &[u8]) -> Option<(AppId, Result<model::Secret, String>)> {
    let number = |at: usize| Some(u32::from_le_bytes(body.get(at..at + 4)?.try_into().ok()?));
    let (app_id, code, length) = (number(0)?, number(4)? as i32, number(8)? as usize);
    if code != eresult::OK {
        return Some((app_id, Err(eresult::describe(code, "product key"))));
    }
    let text = body.get(12..12usize.checked_add(length)?)?;
    let text = String::from_utf8_lossy(text.split(|b| *b == 0).next().unwrap_or_default()).trim().to_owned();
    Some((app_id, if text.is_empty() { Err("Steam has no product key for this game".into()) } else { Ok(model::Secret(text)) }))
}

/// Steam's purchase result details for key activation (EPurchaseResultDetail).
fn key_error(detail: i32, result: i32) -> String {
    match detail {
        9 => "You already own this product",
        13 => "This product isn't available in your region",
        14 => "That key isn't valid",
        15 => "That key has already been used",
        24 => "This needs a game you don't own (for example, the base game)",
        53 => "Too many attempts. Try again in an hour",
        54 => "You own something that prevents this activation",
        _ => return net::eresult::describe(result, &format!("purchase detail {detail}")),
    }
    .into()
}

/// Steam's marks on a license that no longer counts: pending, expired, canceled
/// by the user, by Steam or for a payment that was taken back.
const LICENSE_ENDED: u32 = 0x4 | 0x8 | 0x10 | 0x20 | 0x400;

/// The licenses that count. Steam's list can hold some that have ended.
fn in_force(list: &CMsgClientLicenseList) -> impl Iterator<Item = &c_msg_client_license_list::License> {
    list.licenses.iter().filter(|l| l.flags() & LICENSE_ENDED == 0)
}

fn is_own(license: &c_msg_client_license_list::License, me: SteamId) -> bool {
    [0, model::account_id(me)].contains(&license.owner_id())
}

/// The packages of `me`. The list also has those that the family lends.
fn own_packages(list: &CMsgClientLicenseList, me: SteamId) -> Vec<u32> {
    in_force(list).filter(|l| is_own(l, me)).map(|l| l.package_id()).collect()
}

/// A copy to put in the cart. Steam takes the number of a package or of a bundle.
fn cart_item(article: model::Article, gift: bool, gift_to: Option<SteamId>) -> proto::webui::CAccountCartAddItemsToCartRequestItemToAdd {
    use proto::webui::*;
    let (packageid, bundleid) = match article {
        model::Article::Package(id) => (Some(id), None),
        model::Article::Bundle(id) => (None, Some(id)),
    };
    CAccountCartAddItemsToCartRequestItemToAdd {
        packageid,
        bundleid,
        gift_info: gift_to.map(|id| CartGiftInfo { accountid_giftee: Some(model::account_id(id) as i32), ..Default::default() }),
        flags: Some(AccountCartLineItemFlags { is_gift: Some(gift || gift_to.is_some()), is_private: None }),
        ..Default::default()
    }
}

fn cart_lines(cart: Option<proto::webui::AccountCartContents>) -> Vec<model::CartLine> {
    cart.map(|c| {
        c.line_items
            .iter()
            .map(|l| model::CartLine {
                line_item_id: l.line_item_id(),
                package_id: l.packageid(),
                bundle_id: l.bundleid(),
                price: l.price_when_added.as_ref().map(|p| p.formatted_amount().to_string()).unwrap_or_default(),
                gift_to: l.gift_info.as_ref().map(|g| g.accountid_giftee() as u32).filter(|a| *a != 0),
                is_gift: l.flags.as_ref().is_some_and(|f| f.is_gift()) || l.gift_info.as_ref().is_some_and(|g| g.accountid_giftee() != 0),
            })
            .collect()
    })
    .unwrap_or_default()
}

/// The inventories that are being read (`None`), and those that broke off
/// after some pages: what there is, and the asset after which it goes on.
/// Steam's website soon refuses an account that asks for much, so two pages of
/// Aurora share one answer, and another try does not start from the beginning.
#[derive(Clone, Default)]
struct InventoryReads(std::sync::Arc<std::sync::Mutex<HashMap<(SteamId, AppId, u64), Option<(model::Inventory, u64)>>>>);

impl InventoryReads {
    /// What to start with, or `None` while this inventory is being read.
    fn begin(&self, key: (SteamId, AppId, u64)) -> Option<(model::Inventory, Option<u64>)> {
        match self.0.lock().unwrap().insert(key, None) {
            Some(None) => None,
            Some(Some((inv, after))) => Some((model::Inventory { error: None, ..inv }, Some(after))),
            None => Some((model::Inventory { steam_id: key.0, app_id: key.1, context_id: key.2, ..Default::default() }, None)),
        }
    }

    fn end(&self, inv: &model::Inventory, rest: Option<u64>) {
        let (key, mut reads) = ((inv.steam_id, inv.app_id, inv.context_id), self.0.lock().unwrap());
        match rest {
            Some(after) => reads.insert(key, Some((inv.clone(), after))),
            None => reads.remove(&key),
        };
    }
}

/// Fill an inventory page by page. `page` answers with the items after an
/// asset. If that fails after the first page, the asset to go on from comes back.
async fn read_inventory<F: Future<Output = Result<CEconGetInventoryItemsWithDescriptionsResponse, String>>>(mut inv: model::Inventory, mut start: Option<u64>, page: impl Fn(Option<u64>) -> F) -> (model::Inventory, Option<u64>) {
    // Steam caps a page at 2000 items; stop at a sane total.
    while inv.items.len() < 20_000 {
        let r = match page(start).await {
            Ok(r) => r,
            Err(e) => {
                inv.error = Some(e);
                return (inv, start);
            }
        };
        inv.total = r.total_inventory_count();
        let descs: HashMap<(u64, u64), &CEconItemDescription> = r.descriptions.iter().map(|d| ((d.classid(), d.instanceid()), d)).collect();
        for a in &r.assets {
            let Some(d) = descs.get(&(a.classid(), a.instanceid())) else { continue };
            inv.items.push(econ_item(inv.steam_id, a, d));
        }
        // The same last item again would ask for the same page for ever.
        if !r.more_items() || r.last_assetid() == 0 || start == Some(r.last_assetid()) {
            break;
        }
        start = Some(r.last_assetid());
    }
    if inv.total == 0 {
        inv.total = inv.items.len() as u32;
    }
    (inv, None)
}

fn econ_item(owner: SteamId, a: &CEconAsset, d: &CEconItemDescription) -> model::InventoryItem {
    let color = |c: &str| Some(c.trim_start_matches('#').to_string()).filter(|c| !c.is_empty());
    model::InventoryItem {
        asset_id: a.assetid(),
        class_id: a.classid(),
        amount: a.amount().max(1) as u64,
        name: if d.name().is_empty() { d.market_name().to_string() } else { d.name().to_string() },
        kind: d.r#type().to_string(),
        name_color: color(d.name_color()),
        background: color(d.background_color()),
        icon: d.icon_url().to_string(),
        icon_large: Some(d.icon_url_large().to_string()).filter(|s| !s.is_empty()),
        tradable: d.tradable(),
        marketable: d.marketable(),
        market_hash_name: d.market_hash_name().to_string(),
        description: d.descriptions.iter().filter(|l| !l.value().trim().is_empty()).map(|l| (l.value().to_string(), color(l.color()))).collect(),
        tags: d
            .tags
            .iter()
            .map(|t| (t.localized_category_name().to_string(), t.localized_tag_name().to_string(), color(t.color())))
            .collect(),
        actions: d
            .actions
            .iter()
            .map(|x| (x.name().to_string(), x.link().replace("%owner_steamid%", &owner.to_string()).replace("%assetid%", &a.assetid().to_string())))
            .collect(),
        context_id: a.contextid(),
        owner_notes: d.owner_descriptions.iter().map(|l| l.value().trim().to_string()).filter(|v| !v.is_empty()).collect(),
        trade_hold_days: d.market_tradable_restriction().max(0) as u32,
        market_hold_days: d.market_marketable_restriction().max(0) as u32,
        commodity: d.commodity(),
        market_fee: d.market_fee().parse().ok(),
        card_set: card_set(d.tags.iter().map(|t| (t.category(), t.internal_name())), d.market_hash_name()),
    }
}

/// A trading card's game and foil flag, from Steam's language-independent
/// tag names (`item_class_2` = trading card, `app_<id>`, `cardborder_1` =
/// foil); the market name ("<app>-Card name") is the fallback for the game.
fn card_set<'a>(tags: impl Iterator<Item = (&'a str, &'a str)> + Clone, hash_name: &str) -> Option<(AppId, bool)> {
    let tag = |cat: &str| tags.clone().find(|(c, _)| c.eq_ignore_ascii_case(cat)).map(|(_, n)| n);
    if tag("item_class")? != "item_class_2" {
        return None;
    }
    let app = tag("Game").and_then(|n| n.strip_prefix("app_")?.parse().ok()).or_else(|| hash_name.split_once('-')?.0.parse().ok())?;
    Some((app, tag("cardborder") == Some("cardborder_1")))
}

/// What a profile has equipped, with the video of what moves.
fn equip(info: &mut model::ProfileInfo, items: &CPlayerGetProfileItemsEquippedResponse) {
    let file = |i: &Option<ProfileItem>, of: fn(&ProfileItem) -> &str| i.as_ref().map(of).filter(|s| !s.is_empty()).map(model::art::community_item);
    info.background = file(&items.profile_background, ProfileItem::image_large);
    info.background_video = file(&items.profile_background, ProfileItem::movie_mp4);
    info.background_full = items.profile_background.as_ref().is_some_and(|i| i.equipped_flags() & 1 != 0);
    info.mini_background = file(&items.mini_profile_background, ProfileItem::image_large);
    info.mini_background_video = file(&items.mini_profile_background, ProfileItem::movie_mp4);
    info.animated_avatar = file(&items.animated_avatar, ProfileItem::image_small);
    info.avatar_frame = file(&items.avatar_frame, ProfileItem::image_small);
}

#[cfg(test)]
#[test]
fn a_profile_has_the_videos_of_its_backgrounds() {
    let item = |image: &str, movie: &str| Some(ProfileItem { image_large: Some(image.into()), movie_mp4: Some(movie.into()), equipped_flags: Some(1), ..Default::default() });
    let mut info = model::ProfileInfo::default();
    equip(&mut info, &CPlayerGetProfileItemsEquippedResponse { profile_background: item("items/1/a.jpg", "items/1/a.mp4"), mini_profile_background: item("items/1/b.jpg", ""), ..Default::default() });
    let at = |file: &str| Some(format!("https://shared.fastly.steamstatic.com/community_assets/images/items/1/{file}"));
    assert_eq!((info.background, info.background_video), (at("a.jpg"), at("a.mp4")));
    // A still one has no video.
    assert_eq!((info.mini_background, info.mini_background_video), (at("b.jpg"), None));
    assert!(info.background_full && info.avatar_frame.is_none());
}

/// A profile's community visibility, from its public XML summary.
/// Visibility and VAC status from the profile's public XML summary.
async fn public_summary(steam_id: SteamId) -> (model::Visibility, bool) {
    static HTTP: std::sync::OnceLock<reqwest::Client> = std::sync::OnceLock::new();
    let http = HTTP.get_or_init(|| reqwest::Client::builder().timeout(Duration::from_secs(10)).build().unwrap_or_default());
    let url = format!("https://steamcommunity.com/profiles/{steam_id}/?xml=1");
    let Ok(body) = async { http.get(url).send().await?.text().await }.await else { return (model::Visibility::Unknown, false) };
    let tag = |name: &str| -> Option<String> {
        let open = format!("<{name}>");
        let start = body.find(&open)? + open.len();
        let end = body[start..].find('<')? + start;
        Some(body[start..end].trim().to_string())
    };
    let vis = match tag("visibilityState").as_deref() {
        Some("3") => model::Visibility::Public,
        Some("2") => model::Visibility::FriendsOnly,
        Some("1") => model::Visibility::Private,
        _ => model::Visibility::Unknown,
    };
    (vis, tag("vacBanned").as_deref() == Some("1"))
}


/// This run's session id: stable while the app runs (so reconnecting replaces
/// our own old session), different from any other run or tool signed in to
/// the same account.
fn logon_id() -> u32 {
    static ID: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *ID.get_or_init(|| {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
        let mixed = (nanos as u64) ^ ((std::process::id() as u64) << 32);
        let mixed = mixed.wrapping_mul(0x9E37_79B9_7F4A_7C15);
        ((mixed >> 32) as u32).max(1)
    })
}

/// The Steam library that has a game, if it's installed.
async fn library_with(root: Option<std::path::PathBuf>, app_id: AppId) -> Option<std::path::PathBuf> {
    tokio::task::spawn_blocking(move || local::load(root).ok().and_then(|l| l.games.into_iter().find(|g| g.app_id == app_id)).map(|g| g.library)).await.ok().flatten()
}

async fn subscribe_to(conn: &Connection, app_id: AppId, file_id: u64) -> Result<(), String> {
    let ask = CPublishedFileSubscribeRequest { publishedfileid: Some(file_id), list_type: Some(1), appid: Some(app_id as i32), notify_client: Some(true), include_dependencies: Some(true) };
    let r: Result<CPublishedFileSubscribeResponse, _> = conn.call("PublishedFile.Subscribe#1", &ask).await;
    r.map(|_| ()).map_err(|e| e.to_string())
}

async fn unsubscribe_from(conn: &Connection, app_id: AppId, file_id: u64) -> Result<(), String> {
    let ask = CPublishedFileUnsubscribeRequest { publishedfileid: Some(file_id), list_type: Some(1), appid: Some(app_id as i32), notify_client: Some(true) };
    let r: Result<CPublishedFileUnsubscribeResponse, _> = conn.call("PublishedFile.Unsubscribe#1", &ask).await;
    r.map(|_| ()).map_err(|e| e.to_string())
}

/// Where Steam's folder `userdata` is, with the lists of `local::subscriptions`.
fn list_root(steam_root: &Option<std::path::PathBuf>) -> std::path::PathBuf {
    steam_root.clone().unwrap_or_else(|| store::config_dir().join("steam"))
}

/// Workshop downloads for a game, if it's installed (found in the Steam libraries).
async fn sync_installed(
    conn: Connection,
    me: SteamId,
    cell: u32,
    root: Option<std::path::PathBuf>,
    app_id: AppId,
    items: Vec<u64>,
    options: crate::workshop::SyncOptions,
    sink: Sink,
) {
    let Some(library) = library_with(root, app_id).await else { return };
    let result = crate::workshop::sync(&conn, me, app_id, &library, cell, items, options).await;
    sink(Event::WorkshopSync { app_id, result });
}

/// "+connect_lobby <id>" in a connect string or command line → the lobby.
fn lobby_of(connect: &str) -> u64 {
    let mut words = connect.split_whitespace();
    while let Some(w) = words.next() {
        if w == "+connect_lobby" {
            return words.next().and_then(|id| id.parse().ok()).unwrap_or(0);
        }
    }
    0
}

/// `steam://run/<app>//<args>`: Steam starts the game with these arguments.
fn invite_link(app_id: AppId, connect: &str) -> String {
    let args: String = connect
        .bytes()
        .map(|b| if b.is_ascii_alphanumeric() || b"-_.~+".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") })
        .collect();
    format!("steam://run/{app_id}//{args}")
}

/// Your Steam Family as it was last loaded.
#[derive(Default)]
struct FamilyGate {
    /// Held by whatever loads or changes it: one at a time.
    loading: tokio::sync::Mutex<()>,
    known: std::sync::Mutex<Option<model::Family>>,
}

/// Who plays a shared game, when no copy in the family is left for you.
fn shared_copy_in_use(family: &model::Family, running: &HashMap<AppId, Vec<SteamId>>, app_id: AppId, me: SteamId) -> Option<Vec<SteamId>> {
    let copies = family.copies(app_id, me);
    if copies.first().is_none_or(|yours| *yours == me) {
        return None;
    }
    let others: Vec<SteamId> = running.get(&app_id)?.iter().copied().filter(|id| *id != me).collect();
    (others.len() >= copies.len()).then_some(others)
}

/// Fetch the user's Steam Family status, request personas for non-friend
/// members/inviters, and emit `Event::Family`.
async fn reload_family(gate: &FamilyGate, conn: &Connection, sink: &Sink, me: SteamId, language: &str) {
    let _guard = gate.loading.lock().await;
    let r = crate::account::family(conn, me, language).await;
    if let Ok(f) = &r {
        *gate.known.lock().unwrap() = f.family.clone();
        let mut ids: Vec<SteamId> = f.invites.iter().map(|i| i.inviter).collect();
        if let Some(g) = &f.family {
            ids.extend(g.members.iter().map(|m| m.steam_id).chain(g.invites.iter().map(|i| i.0)));
        }
        ids.retain(|id| *id != me && *id != 0);
        if !ids.is_empty() {
            let _ = conn.send(emsg::CLIENT_REQUEST_FRIEND_DATA, &CMsgClientRequestFriendData { persona_state_requested: Some(PERSONA_FLAGS), friends: ids });
        }
    }
    sink(Event::Family { steam_id: me, result: r });
}

#[cfg(test)]
mod invite_tests {
    #[test]
    fn connect_strings() {
        assert_eq!(super::lobby_of("+connect_lobby 109775243904435019"), 109775243904435019);
        assert_eq!(super::lobby_of("-dev +connect 1.2.3.4"), 0);
        assert_eq!(super::invite_link(477160, "+connect_lobby 5"), "steam://run/477160//+connect_lobby%205");
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn cloud_operations_share_a_lock_only_for_the_same_app() {
        let guard = super::cloud_lock(20).try_lock_owned().unwrap();
        assert!(super::cloud_lock(20).try_lock_owned().is_err());
        assert!(super::cloud_lock(21).try_lock_owned().is_ok());
        drop(guard);
        assert!(super::cloud_lock(20).try_lock_owned().is_ok());
    }

    #[test]
    fn what_the_family_lends_is_not_owned() {
        let license = |package_id, owner_id| proto::c_msg_client_license_list::License { package_id: Some(package_id), owner_id, ..Default::default() };
        let list = proto::CMsgClientLicenseList { eresult: Some(1), licenses: vec![license(7, Some(5)), license(8, Some(6)), license(9, None)] };
        assert_eq!(super::own_packages(&list, 76561197960265728 + 5), [7, 9]);
    }

    #[test]
    fn a_bundle_is_added_and_listed_by_its_own_number() {
        use model::Article;
        use proto::webui::{AccountCartContents, AccountCartLineItem};
        let bundle = super::cart_item(Article::Bundle(232), false, None);
        assert_eq!((bundle.bundleid, bundle.packageid, bundle.gift_info.is_some(), bundle.flags.unwrap().is_gift()), (Some(232), None, false, false));
        let gift = super::cart_item(Article::Package(7), false, Some(76561197960265729));
        assert_eq!((gift.bundleid, gift.packageid, gift.gift_info.unwrap().accountid_giftee(), gift.flags.unwrap().is_gift()), (None, Some(7), 1, true));

        let line = |id, packageid, bundleid| AccountCartLineItem { line_item_id: Some(id), packageid, bundleid, ..Default::default() };
        let lines = super::cart_lines(Some(AccountCartContents { line_items: vec![line(1, Some(232), None), line(2, None, Some(232))], ..Default::default() }));
        assert_eq!(lines.iter().map(|l| l.article()).collect::<Vec<_>>(), [Article::Package(232), Article::Bundle(232)]);
    }

    #[tokio::test]
    async fn an_inventory_is_read_to_its_last_page() {
        use proto::{CEconAsset, CEconGetInventoryItemsWithDescriptionsResponse as Page, CEconItemAction, CEconItemDescription};
        let page = |asset: u64, more: bool| Page {
            assets: vec![CEconAsset { assetid: Some(asset), classid: Some(9), ..Default::default() }],
            descriptions: vec![CEconItemDescription {
                classid: Some(9),
                name: Some("Blue pen".into()),
                actions: vec![CEconItemAction { link: Some("steam://S%owner_steamid%A%assetid%".into()), name: Some("Look at it".into()) }],
                ..Default::default()
            }],
            more_items: Some(more),
            last_assetid: Some(asset),
            total_inventory_count: Some(2),
            ..Default::default()
        };
        let theirs = || model::Inventory { steam_id: 5, ..Default::default() };
        let ids = |inv: &model::Inventory| inv.items.iter().map(|i| i.asset_id).collect::<Vec<_>>();
        let (whole, rest) = super::read_inventory(theirs(), None, |start| std::future::ready(Ok(if start.is_none() { page(11, true) } else { page(12, false) }))).await;
        assert_eq!((ids(&whole), whole.total, whole.error, rest), (vec![11, 12], 2, None, None));
        assert_eq!(whole.items[1].actions[0].1, "steam://S5A12");
        // Steam that keeps sending the same page is asked twice, not for ever.
        assert_eq!(super::read_inventory(theirs(), None, |_| std::future::ready(Ok(page(11, true)))).await.0.items.len(), 2);

        // The second page fails: the first one is kept, and the next try goes on after it.
        let (reads, key) = (super::InventoryReads::default(), (5, 0, 0));
        let (inv, start) = reads.begin(key).unwrap();
        assert!(start.is_none() && reads.begin(key).is_none(), "it is being read");
        let (broken, rest) = super::read_inventory(inv, start, |start| std::future::ready(if start.is_none() { Ok(page(11, true)) } else { Err("busy".into()) })).await;
        assert_eq!((ids(&broken), broken.error.as_deref(), rest), (vec![11], Some("busy"), Some(11)));
        reads.end(&broken, rest);
        let (inv, start) = reads.begin(key).unwrap();
        let (whole, rest) = super::read_inventory(inv, start, |start| std::future::ready(Ok(page(start.unwrap() + 1, false)))).await;
        assert_eq!((ids(&whole), whole.error.as_deref(), rest), (vec![11, 12], None, None));
        reads.end(&whole, rest);
        assert_eq!(reads.begin(key).map(|(inv, start)| (inv.items.len(), start)), Some((0, None)), "a finished one is read anew");
    }

    #[test]
    fn a_new_connection_asks_for_every_friend_again() {
        let known = model::Persona { steam_id: 1, name: "Ferris".into(), ..Default::default() };
        let nameless = model::Persona { steam_id: 1, ..Default::default() };
        // The full list after a reconnect: what we know may be out of date.
        assert!(super::needs_persona(false, Some(&known)));
        assert!(super::needs_persona(false, None));
        // Changes to the list: only friends we don't know yet.
        assert!(!super::needs_persona(true, Some(&known)));
        assert!(super::needs_persona(true, Some(&nameless)));
        assert!(super::needs_persona(true, None));
    }

    #[test]
    fn trading_cards_know_their_set() {
        let card = [("Game", "app_365360"), ("item_class", "item_class_2"), ("cardborder", "cardborder_0")];
        assert_eq!(super::card_set(card.iter().copied(), "365360-The Goblins"), Some((365360, false)));
        let foil = [("item_class", "item_class_2"), ("cardborder", "cardborder_1")];
        assert_eq!(super::card_set(foil.iter().copied(), "20920-Zoltan (Foil)"), Some((20920, true)));
        let emoticon = [("Game", "app_365360"), ("item_class", "item_class_4")];
        assert_eq!(super::card_set(emoticon.iter().copied(), "365360-:goblin:"), None);
        assert_eq!(super::card_set([("Rarity", "Rare")].iter().copied(), "AK-47 | Redline"), None);
    }
}

fn validate_support_ticket_url(url: &str) -> Result<reqwest::Url, String> {
    crate::market::validate_steam_url(url, "help.steampowered.com").map_err(|_| "not a Steam Support link".to_string())
}

/// The queue in the order asked for; games not in `order` follow, in the
/// order they were, so nothing is ever dropped.
fn reorder(queue: std::collections::VecDeque<crate::download::InstallRequest>, order: &[AppId]) -> std::collections::VecDeque<crate::download::InstallRequest> {
    let mut rest: Vec<_> = queue.into_iter().collect();
    let mut out = std::collections::VecDeque::with_capacity(rest.len());
    for id in order {
        if let Some(i) = rest.iter().position(|r| r.app_id == *id) {
            out.push_back(rest.remove(i));
        }
    }
    out.extend(rest);
    out
}

#[cfg(test)]
mod reorder_tests {
    use super::reorder;

    fn q(ids: &[u32]) -> std::collections::VecDeque<crate::download::InstallRequest> {
        ids.iter().map(|&app_id| crate::download::InstallRequest { app_id, ..Default::default() }).collect()
    }
    fn ids(q: &std::collections::VecDeque<crate::download::InstallRequest>) -> Vec<u32> {
        q.iter().map(|r| r.app_id).collect()
    }

    #[test]
    fn moves_and_keeps_the_rest() {
        assert_eq!(ids(&reorder(q(&[1, 2, 3, 4]), &[3, 1])), vec![3, 1, 2, 4]);
        // Unknown ids are ignored; nothing is dropped or duplicated.
        assert_eq!(ids(&reorder(q(&[1, 2]), &[9, 2, 2])), vec![2, 1]);
        assert_eq!(ids(&reorder(q(&[]), &[1])), Vec::<u32>::new());
    }

    #[test]
    fn support_ticket_url_rejects_traversal_and_bad_origins() {
        for bad in [
            "https://help.steampowered.com/en/%2e%2e/admin",
            "https://help.steampowered.com/en/../admin",
            "https://help.steampowered.com.evil.tld/en/",
            "https://user@help.steampowered.com/en/",
            "http://help.steampowered.com/en/",
        ] {
            assert!(super::validate_support_ticket_url(bad).is_err(), "must reject {bad}");
        }
        assert!(super::validate_support_ticket_url("https://help.steampowered.com/en/wizard/HelpRequest/HT-1234").is_ok());
    }

    #[test]
    fn disconnected_playtime_request_filters_and_maps_fields() {
        let steam_id: model::SteamId = 76561198000000123;
        let expected_owner = model::account_id(steam_id);
        let sessions = vec![
            crate::offline::PlaySession { app_id: 440, start: 1_700_000_000, seconds: 300, offline: true, reported: false },
            // Already reported: must be skipped.
            crate::offline::PlaySession { app_id: 570, start: 1_700_000_500, seconds: 600, offline: true, reported: true },
            // Zero seconds: must be skipped.
            crate::offline::PlaySession { app_id: 730, start: 1_700_000_900, seconds: 0, offline: false, reported: false },
            // Disconnected (not offline mode) with large seconds clamped to u32::MAX.
            crate::offline::PlaySession { app_id: 730, start: 1_700_001_000, seconds: u64::from(u32::MAX) + 50, offline: false, reported: false },
        ];

        let (req, unsent) = super::build_disconnected_playtime_request(steam_id, &sessions).expect("should build request");
        assert_eq!(unsent.len(), 2);
        assert_eq!(req.play_sessions.len(), 2);

        assert_eq!(req.play_sessions[0].appid, Some(440));
        assert_eq!(req.play_sessions[0].session_time_start, Some(1_700_000_000));
        assert_eq!(req.play_sessions[0].seconds, Some(300));
        assert_eq!(req.play_sessions[0].offline, Some(true));
        assert_eq!(req.play_sessions[0].owner, Some(expected_owner));

        assert_eq!(req.play_sessions[1].appid, Some(730));
        assert_eq!(req.play_sessions[1].session_time_start, Some(1_700_001_000));
        assert_eq!(req.play_sessions[1].seconds, Some(u32::MAX));
        assert_eq!(req.play_sessions[1].offline, Some(false));
        assert_eq!(req.play_sessions[1].owner, Some(expected_owner));

        // When all sessions are already reported or zero-second, returns None.
        let none = super::build_disconnected_playtime_request(steam_id, &sessions[1..3]);
        assert!(none.is_none());
    }

    #[test]
    fn build_games_played_includes_owner_pid_and_multi_game_list() {
        let me: model::SteamId = 76561198000000123;
        let expected_owner = model::account_id(me);

        let cleared = super::build_games_played(me, &[]);
        assert!(cleared.games_played.is_empty());
        assert_eq!(cleared.client_os_type, Some(super::OS_TYPE_WIN11));

        let msg = super::build_games_played(me, &[(730, 4242), (440, 0)]);
        assert_eq!(msg.client_os_type, Some(super::OS_TYPE_WIN11));
        assert_eq!(msg.games_played.len(), 2);
        assert_eq!(msg.games_played[0].game_id, Some(730));
        assert_eq!(msg.games_played[0].owner_id, Some(expected_owner));
        assert_eq!(msg.games_played[0].process_id, Some(4242));
        assert_eq!(msg.games_played[1].game_id, Some(440));
        assert_eq!(msg.games_played[1].owner_id, Some(expected_owner));
        assert_eq!(msg.games_played[1].process_id, None);
    }

    #[test]
    fn rich_presence_broadcast_filters_offline_and_non_friends() {
        use model::{Persona, PersonaState, Relationship};
        use std::collections::HashMap;
        let mut friends = HashMap::new();
        friends.insert(10, Relationship::Friend);
        friends.insert(20, Relationship::Friend);
        friends.insert(30, Relationship::Friend);
        friends.insert(40, Relationship::Blocked);
        friends.insert(50, Relationship::RequestRecipient);

        let mut personas = HashMap::new();
        personas.insert(10, Persona { steam_id: 10, state: PersonaState::Online, ..Default::default() });
        personas.insert(20, Persona { steam_id: 20, state: PersonaState::Offline, ..Default::default() });
        // 30 has no persona yet (e.g. immediately after reconnect): still included.
        personas.insert(40, Persona { steam_id: 40, state: PersonaState::Online, ..Default::default() });

        assert_eq!(super::rich_presence_broadcast_targets(&friends, &personas), vec![10, 30]);
    }

    #[tokio::test]
    async fn one_task_looks_for_games_that_were_left_running() {
        let sink: crate::Sink = std::sync::Arc::new(|_| {});
        let mut st = session(&net::Connection::loopback().0, 76561198000000124, 76561198000000999);
        st.steam_root = Some("/nowhere".into());
        st.apps.insert(4_100_000_001, Default::default());
        st.leftover = vec![(4_100_000_001, "/nowhere/game".into())];
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        // Each load of the library and each reconnection ask for a look.
        for _ in 0..3 {
            st.flush_cloud(&sink, &tx);
        }
        let games = rx.recv().await.unwrap();
        assert_eq!(games, st.leftover);
        tokio::time::sleep(3 * super::LEFTOVER_CHECK).await;
        assert!(rx.try_recv().is_err());
        // A start that isn't over yet may take the saves with it.
        let start = st.new_start(4_100_000_001).unwrap();
        assert!(st.new_start(4_100_000_001).is_none());
        st.settle_leftover(games.clone(), &sink, &tx);
        assert_eq!(st.leftover, games);
        drop(start);
        // So may a move.
        let moving = super::cloud_lock(4_100_000_001).try_lock_owned().unwrap();
        st.settle_leftover(rx.recv().await.unwrap(), &sink, &tx);
        assert_eq!(st.leftover, games);
        drop(moving);
        st.settle_leftover(rx.recv().await.unwrap(), &sink, &tx);
        assert!(st.leftover.is_empty());

        // Somebody waits for it. Without the library nothing is known about its saves.
        st.leftover = games.clone();
        let apps = std::mem::take(&mut st.apps);
        st.look_at_left_games(&tx);
        st.apps = apps;
        st.look_at_left_games(&tx);
        assert_eq!(rx.recv().await.unwrap(), games);
        assert!(rx.try_recv().is_err());
    }

    #[tokio::test]
    async fn private_games_are_known_without_steam_too() {
        let (me, (tx, mut rx)) = (76561198000000126, tokio::sync::mpsc::unbounded_channel());
        let sink: crate::Sink = std::sync::Arc::new(move |event| _ = tx.send(event));
        assert_eq!(crate::offline::private_apps(me), None, "Steam never told");
        assert!(matches!(super::private_apps(me, vec![620]), crate::Event::PrivateApps(Some(list)) if list == [620]));
        // Nobody answers this one.
        let (conn, _) = net::Connection::loopback();
        session(&conn, me, 76561198000000999).load_private_apps(None, &sink);
        assert!(matches!(rx.recv().await.unwrap(), crate::Event::PrivateApps(None)));
        assert_eq!(crate::offline::private_apps(me), Some(vec![620]));
        super::private_apps(me, Vec::new());
        assert_eq!(crate::offline::private_apps(me), Some(Vec::new()), "none is private any more");
    }

    #[tokio::test]
    async fn a_question_to_the_market_ends_with_the_session() {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let sink: crate::Sink = std::sync::Arc::new(move |event| _ = tx.send(event));
        // The other end stays: a connection that is closed would be an answer.
        let (conn, _steam) = net::Connection::loopback();
        let mut st = session(&conn, 76561198000000128, 76561198000000999);
        // It waits for a sign-in to the website that nobody answers.
        st.market_price(730, "Case".into(), 3, String::new(), false, &sink);
        drop(sink);
        let next = std::time::Duration::from_millis(200);
        assert!(tokio::time::timeout(next, rx.recv()).await.is_err());
        drop(st);
        assert!(tokio::time::timeout(next, rx.recv()).await.expect("the task is gone").is_none());
    }

    #[tokio::test]
    async fn an_upload_that_waited_for_another_sync_is_seen() {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let sink: crate::Sink = std::sync::Arc::new(move |event| _ = tx.send(event));
        let (me, app_id) = (76561198000000125, 4_100_000_002);
        let st = session(&net::Connection::loopback().0, me, 76561198000000999);
        let mut state = crate::State::default();
        // The page of the game looks at the cloud while the game closes.
        let look = super::cloud_lock(app_id).try_lock_owned().unwrap();
        let target = crate::cloud::Target { app_id, steam_id: me, install_dir: "/nowhere".into(), steam_root: None, config: None, cell_id: 0, prefix_user: None };
        st.upload_saves(app_id, target, &sink, false);
        state.apply(&rx.recv().await.unwrap());
        state.apply(&crate::Event::CloudReport { report: model::CloudReport { app_id, ..Default::default() }, held_launch: None });
        assert!(state.cloud_syncing.is_empty() && state.cloud_sending.is_empty());
        drop(look);
        state.apply(&rx.recv().await.unwrap());
        assert!(state.cloud_syncing.contains(&app_id) && state.cloud_sending.contains(&app_id));
    }

    /// `me` with one friend, in a game while another session is playing.
    fn session(conn: &net::Connection, me: model::SteamId, friend: model::SteamId) -> super::Online {
        use std::collections::HashMap;
        let (ipc, _) = crate::ipc::Server::start();
        super::Online {
            licenses: Vec::new(),
            gone: Default::default(),
            library_load: Default::default(),
            broadcast: Default::default(),
            prices: Default::default(),
            conn: conn.clone(),
            me,
            account: "tester".into(),
            friends: HashMap::from([(friend, model::Relationship::Friend)]),
            clans: HashMap::new(),
            personas: HashMap::from([(friend, model::Persona { steam_id: friend, state: model::PersonaState::Online, ..Default::default() })]),
            friend_games: HashMap::new(),
            family: Default::default(),
            limits: Default::default(),
            limits_tx: tokio::sync::mpsc::unbounded_channel().0,
            again: Default::default(),
            kept_out: Default::default(),
            family_running: HashMap::new(),
            apps: HashMap::new(),
            playing: vec![(730, 1234)],
            rich_presence: HashMap::from([(730, vec![("steam_display".into(), "#Status_Playing".into())])]),
            playing_blocked: true,
            running: HashMap::from([(730, 1234)]),
            stop_flags: HashMap::new(),
            cell_id: 0,
            download_cell: None,
            names_asked: Default::default(),
            nicknames: Default::default(),
            download_host: None,
            steam_root: None,
            cloud_off: Default::default(),
            launched_dirs: HashMap::new(),
            leftover: Vec::new(),
            limited_open: Vec::new(),
            watching: false,
            starts: HashMap::new(),
            queue: Default::default(),
            active_req: None,
        failed: HashMap::new(),
            downloads_restored: false,
            apps_fresh: false,
            tools: Vec::new(),
            without_tools: Default::default(),
            verifying: HashMap::new(),
            active: None,
            with_steam: Default::default(),
            limit_kbps: 0,
            concurrency: 16,
            refresh_token: String::new(),
            web: Default::default(),
            web_window: Default::default(),
            web_views: Default::default(),
            maybe_paid: None,
            inventory_reads: Default::default(),
            ipc,
            launch_tokens: HashMap::new(),
            launch_layouts: HashMap::new(),
            pad_users: Default::default(),
            vpad_users: HashMap::new(),
            official: HashMap::new(),
            drm_relaunch: Default::default(),
            country: String::new(),
            wallet_currency: None,
            wallet_country: Default::default(),
            auth: crate::ipc::Auth::new(0),
            link: crate::Link::Online,
            want_online: true,
            from_offline: false,
            generation: 0,
            last_rx: std::time::Instant::now(),
            probing: false,
            persona_state: model::PersonaState::Online,
            unconnected_play: HashMap::new(),
            auto_paused: false,
            held: false,
            auto_downloads: true,
            update_rules: Default::default(),
            updates_open: true,
            storage: Default::default(),
            cache_dirty: false,
            cache_saved: std::time::Instant::now(),
            active_groups: Default::default(),
            clan_chats: Default::default(),
            voice: crate::voice::Voice::idle(),
            shader_jobs: Default::default(),
            pages: Default::default(),
            remote_pcs: crate::client_comm::Watch::new(0),
            pages_language: String::new(),
            prefix_setups: Default::default(),
            preparing: Default::default(),
        }
    }

    /// Nothing starts here: outside of a runtime, a thread for it would panic.
    #[test]
    fn steam_installs_no_game_that_aurora_downloads() {
        use crate::{Errand, Event};
        let told: std::sync::Arc<std::sync::Mutex<Vec<String>>> = Default::default();
        let seen = told.clone();
        let sink: crate::Sink = std::sync::Arc::new(move |e| match e {
            Event::HandOverFailed { errand: Errand::Install(_), error } => told.lock().unwrap().push(error),
            Event::Error(e) => told.lock().unwrap().push(e),
            _ => {}
        });
        let rt = tokio::runtime::Runtime::new().unwrap();
        let mut st = rt.block_on(async { session(&net::Connection::loopback().0, 76561198000000123, 76561198000000999) });
        st.active = Some((1, Default::default()));
        st.queue = q(&[2]);
        // What a cancelled download has left is being deleted.
        let _discarding = crate::tools::Changing::start(4, crate::tools::UNINSTALLING);
        for app_id in 1..=4 {
            st.hand_over(Errand::Install(app_id), |id| id == 3, &sink);
        }
        let said: Vec<String> = seen.lock().unwrap().drain(..).collect();
        assert!(said.len() == 4 && said[..2].iter().all(|e| e.starts_with("Aurora is downloading this game.")), "{said:?}");
        assert!(said[2..].iter().all(|e| e == "Wait for the file operation to finish first."), "{said:?}");
        assert!(st.with_steam.lock().unwrap().is_empty());

        // The other way round: Steam works on it, has done it, or was told not to.
        let root = std::env::temp_dir().join(format!("aurora-with-steam-{}", std::process::id()));
        std::fs::create_dir_all(root.join("steamapps")).unwrap();
        let file = root.join("steamapps/appmanifest_9.acf");
        let record = |flags| std::fs::write(&file, format!(r#""AppState" {{ "appid" "9" "name" "Game 9" "installdir" "Game 9" "StateFlags" "{flags}" }}"#)).unwrap();
        st.steam_root = Some(root.clone());
        let folders = || super::libraries(Some(&root));
        let looks = std::cell::Cell::new(0);
        let works = || looks.set(looks.get() + 1);
        let wait = |runs: bool| rt.block_on(super::steam_installs(9, folders, move || runs, works, std::time::Duration::from_millis(1)));
        record(1026);
        assert!(!st.left_to_steam(9), "nobody asked Steam");
        // Asked twice. Until it has the request there is nothing on record.
        std::fs::remove_file(&file).unwrap();
        let asked = |handed| super::asked_steam(&st.with_steam, 9, handed);
        let ask = || st.with_steam.lock().unwrap().entry(9).or_default().asking += 1;
        ask();
        assert!(st.left_to_steam(9), "it is on its way");
        assert!(!asked(false) && st.with_steam.lock().unwrap().is_empty(), "Steam could not be reached");
        (ask(), ask());
        assert!(asked(true) && st.left_to_steam(9));
        assert!(!asked(true), "one waits for the end already");
        assert!(!st.left_to_steam(9), "its window may have been closed");
        record(1026);
        assert!(st.left_to_steam(9) && !wait(false), "Steam was closed before the end");
        assert_eq!(looks.get(), 12);

        // Aurora began with it before Steam was given its answer.
        let ours = std::sync::Arc::new(depot::Progress::default());
        st.with_steam.lock().unwrap().get_mut(&9).unwrap().ours = Some(ours.clone());
        let paused = || ours.paused.load(std::sync::atomic::Ordering::Relaxed);
        super::pause_for_steam(&st.with_steam, 9, &sink);
        super::pause_for_steam(&st.with_steam, 9, &sink);
        assert!(paused() && seen.lock().unwrap().len() == 1, "told once");
        assert!(st.with_steam.lock().unwrap()[&9].ours());
        ours.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
        assert!(!st.with_steam.lock().unwrap()[&9].ours(), "Steam's end counts again");
        record(4);
        assert!(!st.left_to_steam(9) && wait(true) && wait(false));
        std::fs::remove_dir_all(&root).unwrap();
        assert!(!st.left_to_steam(9));
    }

    #[tokio::test]
    async fn a_queued_download_that_starts_at_once_changes_places_with_the_running_one() {
        use crate::Event;
        use std::sync::atomic::Ordering::Relaxed;
        use std::sync::{Arc, Mutex};
        let log: Arc<Mutex<Vec<String>>> = Default::default();
        let seen = log.clone();
        let sink: crate::Sink = Arc::new(move |e| {
            log.lock().unwrap().push(match e {
                Event::DownloadQueue(q) => format!("{:?}", q.iter().map(|r| r.app_id).collect::<Vec<_>>()),
                Event::DownloadsHeld(on) => format!("held {on}"),
                Event::DownloadsCleared(ids) => format!("cleared {ids:?}"),
                Event::DownloadFinished { app_id, result } => format!("{app_id} {}", result.is_ok()),
                _ => "?".into(),
            })
        });
        let told = || std::mem::take(&mut *seen.lock().unwrap());
        let mut st = session(&net::Connection::loopback().0, 76561198000000123, 76561198000000999);
        let running = |st: &mut super::Online, id: u32| {
            let progress = Arc::new(depot::Progress::default());
            st.active = Some((id, progress.clone()));
            st.active_req = q(&[id]).pop_front();
            progress
        };
        let one = running(&mut st, 1);
        st.queue = q(&[2, 3]);
        assert!(!st.start_download(3, &sink), "the running one has to stop first");
        assert_eq!((ids(&st.queue), told()), (vec![3, 1, 2], vec!["[3, 1, 2]".to_string()]));
        assert!(one.cancel.load(Relaxed) && one.set_aside.load(Relaxed) && st.active_req.is_none());
        // It stops: no failure, and it is only in the queue.
        sink(st.download_ended(1, Err(crate::download::SET_ASIDE.into())));
        assert_eq!((ids(&st.queue), told(), st.active.is_none()), (vec![3, 1, 2], vec!["cleared [1]".to_string()], true));

        // One that gets to its end before it can stop is done.
        running(&mut st, 4);
        st.queue = q(&[5]);
        st.start_download(5, &sink);
        told();
        sink(st.download_ended(4, Ok(String::new())));
        assert_eq!((ids(&st.queue), told()), (vec![5], vec!["4 true".to_string()]));

        // All are paused: nothing starts, until one is asked for.
        let six = running(&mut st, 6);
        st.hold_downloads(true, &sink);
        assert!(six.paused.load(Relaxed));
        assert!(!st.start_download(6, &sink), "it runs already");
        assert!(!six.paused.load(Relaxed) && !six.cancel.load(Relaxed));
        assert_eq!(told(), ["held true", "held false", "[5]"]);
        sink(st.download_ended(6, Err("no server".into())));
        (st.link, st.apps_fresh) = (crate::Link::Online, true);
        st.hold_downloads(true, &sink);
        told();
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        st.pump(&sink, &tx);
        assert_eq!((told(), ids(&st.queue), st.active.is_none()), (vec!["[5]".to_string()], vec![5], true));
        st.start_download(77, &sink);
        assert!(st.held, "one that isn't there ends no pause");
        assert!(st.start_download(5, &sink), "nothing is in its way");
        assert!(!st.held);
    }

    /// An invented library that has a record of these games.
    fn library(name: &str, ids: &[u32]) -> std::path::PathBuf {
        let top = std::env::temp_dir().join(format!("sir-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&top);
        std::fs::create_dir_all(top.join("steamapps/common")).unwrap();
        for id in ids {
            std::fs::write(top.join(format!("steamapps/appmanifest_{id}.acf")), "").unwrap();
        }
        top
    }

    /// A session without a game that runs, for updates of the games 1 to 4 there.
    fn waiting(library: &std::path::Path) -> (super::Online, impl Fn(u32) -> crate::download::InstallRequest) {
        let mut st = session(&net::Connection::loopback().0, 76561198000000127, 76561198000000999);
        st.running.clear();
        st.apps_fresh = true;
        st.apps = (1..5).map(|id| (id, app(id, &format!("Game {id}")))).collect();
        let library = library.to_path_buf();
        (st, move |app_id| crate::download::InstallRequest { app_id, auto: true, library: library.clone(), steam_root: library.clone(), ..Default::default() })
    }

    #[tokio::test]
    async fn automatic_updates_keep_to_their_hours() {
        use crate::download::InstallRequest;
        use std::sync::atomic::Ordering::Relaxed;
        use std::sync::{Arc, Mutex};
        let last: Arc<Mutex<Vec<(u32, bool)>>> = Default::default();
        let told = last.clone();
        let sink: crate::Sink = Arc::new(move |e| {
            if let crate::Event::DownloadQueue(q) = e {
                *last.lock().unwrap() = q.iter().map(|r| (r.app_id, r.waits)).collect();
            }
        });
        let told = || told.lock().unwrap().clone();
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let top = library("hours", &[1, 3, 4]);
        let (mut st, auto) = waiting(&top);
        let run = |st: &mut super::Online, req: InstallRequest| {
            let progress = Arc::new(depot::Progress::default());
            progress.download_total.store(100, Relaxed);
            progress.downloaded.store(40, Relaxed);
            (st.active, st.active_req) = (Some((req.app_id, progress.clone())), Some(req));
            progress
        };

        // It runs from 22 on. At 6 it makes room and keeps what it has.
        st.update_rules.hours = Some((22, 6));
        let p = run(&mut st, auto(1));
        st.queue = q(&[2]);
        st.keep_update_hours(5, &sink, &tx);
        assert!(!p.cancel.load(Relaxed));
        p.paused.store(true, Relaxed);
        st.keep_update_hours(6, &sink, &tx);
        assert!(!p.cancel.load(Relaxed), "a game that runs has paused it, and the queue with it");
        p.paused.store(false, Relaxed);
        st.keep_update_hours(6, &sink, &tx);
        assert!(p.cancel.load(Relaxed) && p.set_aside.load(Relaxed) && st.active_req.is_none());
        assert_eq!((told(), st.queue[0].fetched), (vec![(1, true), (2, false)], (40, 100)));
        st.download_ended(1, Err(crate::download::SET_ASIDE.into()));

        // One that the player asked for goes on at any hour.
        let two = st.queue.remove(1).unwrap();
        let p = run(&mut st, two);
        st.keep_update_hours(12, &sink, &tx);
        assert!(!p.cancel.load(Relaxed));
        // So does an update after it is asked for: by hand, at once, or first in the list.
        st.add_download(InstallRequest { auto: false, ..auto(1) });
        assert!(!st.queue[0].auto && st.queue[0].fetched == (40, 100));
        st.queue = [auto(1), auto(3)].into();
        st.reorder_downloads(&[1, 3], 1);
        assert!(st.queue.iter().all(|r| r.auto), "nothing has moved");
        st.reorder_downloads(&[3, 1], 1);
        assert!(st.queue.iter().all(|r| r.auto), "the one that comes first now wasn't touched");
        st.reorder_downloads(&[1, 3], 1);
        assert_eq!(st.queue.iter().map(|r| (r.app_id, r.auto)).collect::<Vec<_>>(), [(1, false), (3, true)]);
        st.reorder_downloads(&[3, 1], 3);
        st.queue[1].auto = true;
        run(&mut st, auto(4));
        st.start_download(4, &sink);
        assert!(!st.active_req.as_ref().unwrap().auto, "gone on with after a pause");
        // Another one that Aurora asks for by itself changes nothing.
        st.add_download(auto(3));
        assert!(!st.queue[0].auto);

        // The hours begin: they are next again. A game that has gone meanwhile isn't installed.
        st.queue = [auto(1)].into();
        st.tell_queue(&sink);
        assert_eq!(told(), [(1, true)]);
        st.keep_update_hours(22, &sink, &tx);
        assert_eq!(told(), [(1, false)]);
        (st.active, st.active_req) = (None, None);
        std::fs::remove_file(top.join("steamapps/appmanifest_1.acf")).unwrap();
        st.pump(&sink, &tx);
        assert!(st.queue.is_empty() && st.active.is_none());
        let _ = std::fs::remove_dir_all(&top);
    }

    #[tokio::test]
    async fn automatic_updates_keep_away_from_games_that_run() {
        let sink: crate::Sink = std::sync::Arc::new(|_| {});
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let top = library("beside", &[1, 2]);
        let (mut st, auto) = waiting(&top);
        let active = |st: &super::Online| st.active.as_ref().map(|a| a.0);
        // The hours begin while game 1 runs.
        st.update_rules.hours = Some((22, 6));
        st.queue = [auto(1), auto(2)].into();
        st.keep_update_hours(12, &sink, &tx);
        st.running.insert(1, 4242);
        st.keep_update_hours(22, &sink, &tx);
        assert_eq!(active(&st), None);
        assert!(!st.waits(&st.queue[0]) && st.holds_files(1), "it comes next");
        // It allows the others beside it, never its own.
        st.update_rules.beside_game.insert(1, true);
        st.keep_update_hours(22, &sink, &tx);
        assert_eq!((active(&st), st.queue.len()), (Some(2), 1));
        (st.active, st.active_req) = (None, None);
        st.keep_update_hours(22, &sink, &tx);
        assert_eq!(active(&st), None);
        // What is asked for goes on.
        st.update_rules = Default::default();
        st.queue.push_back(crate::download::InstallRequest { auto: false, ..auto(3) });
        st.pump(&sink, &tx);
        assert_eq!(active(&st), Some(3));
        (st.active, st.active_req) = (None, None);
        st.running.clear();
        // Its shaders are compiled before a start.
        st.shader_jobs.insert(1, Default::default());
        st.pump(&sink, &tx);
        assert_eq!(active(&st), None);
        st.shader_jobs.clear();
        st.keep_update_hours(22, &sink, &tx);
        assert_eq!(active(&st), Some(1), "without a change of the hours");
        let _ = std::fs::remove_dir_all(&top);
    }

    #[tokio::test]
    async fn an_update_waits_for_the_player_once_updates_are_off() {
        let sink: crate::Sink = std::sync::Arc::new(|_| {});
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let top = library("off", &[1, 2]);
        let (mut st, auto) = waiting(&top);
        let active = |st: &super::Online| st.active.as_ref().map(|a| a.0);
        st.update_rules.hours = Some((22, 6));
        st.queue = [auto(1), auto(2)].into();
        st.keep_update_hours(12, &sink, &tx);
        // Turned off for all games, or for this one.
        for (all, own) in [(false, None), (true, Some(false))] {
            st.auto_downloads = all;
            st.update_rules.by_itself = own.map(|own| [(1, own), (2, own)].into()).unwrap_or_default();
            st.keep_update_hours(22, &sink, &tx);
            assert!(st.active.is_none() && st.queue.iter().all(|r| st.waits(r)));
        }
        // One of them is still updated by itself.
        st.auto_downloads = false;
        st.update_rules.by_itself = [(2, true)].into();
        st.keep_update_hours(22, &sink, &tx);
        assert_eq!(active(&st), Some(2));
        (st.active, st.active_req) = (None, None);
        assert!(st.start_download(1, &sink));
        st.pump(&sink, &tx);
        assert_eq!(active(&st), Some(1), "asked for by the player");
        let _ = std::fs::remove_dir_all(&top);
    }

    /// The game goes to another library, or gets another job, while its update waits.
    #[tokio::test]
    async fn an_update_that_waits_follows_its_game() {
        let sink: crate::Sink = std::sync::Arc::new(|_| {});
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let (old, new) = (library("follow-old", &[1, 2]), library("follow-new", &[]));
        std::fs::write(old.join("steamapps/libraryfolders.vdf"), format!(r#""libraryfolders" {{ "0" {{ "path" {old:?} }} "1" {{ "path" {new:?} }} }}"#)).unwrap(); // quoted, and with two backslashes on Windows
        let move_record = |id: u32| std::fs::rename(old.join(format!("steamapps/appmanifest_{id}.acf")), new.join(format!("steamapps/appmanifest_{id}.acf"))).unwrap();
        let (mut st, auto) = waiting(&old);
        st.update_rules.hours = Some((22, 6));
        st.queue = [crate::download::InstallRequest { fetched: (40, 100), ..auto(1) }, auto(2)].into();
        st.keep_update_hours(12, &sink, &tx);
        // Nothing works on the files, so they can go. A start or a copy would have those of two builds.
        assert!(!st.holds_files(1) && st.half_updated(1) && !st.half_updated(2));
        st.storage.lock().unwrap().moving.insert(1, Default::default());
        st.storage.lock().unwrap().backing_up.insert(2, Default::default());
        st.keep_update_hours(22, &sink, &tx);
        assert!(st.active.is_none(), "not while they are copied");
        move_record(1);
        *st.storage.lock().unwrap() = Default::default();
        st.keep_update_hours(12, &sink, &tx);
        assert_eq!((&st.queue[0].library, st.queue[0].fetched), (&new, (40, 100)));
        // The official client is at work on the update, and then it has done it.
        let record = |flags| std::fs::write(new.join("steamapps/appmanifest_1.acf"), format!(r#""AppState" {{ "appid" "1" "name" "Game 1" "installdir" "Game 1" "StateFlags" "{flags}" }}"#)).unwrap();
        record(1026);
        assert!(!st.follow_games());
        record(4);
        let one = st.queue[0].clone();
        assert!(st.follow_games() && st.queue.iter().all(|r| r.app_id == 2));
        record(6);
        st.queue.push_front(one);
        // Moved, and then asked for by hand.
        move_record(2);
        st.add_download(crate::download::InstallRequest { auto: false, library: new.clone(), ..auto(2) });
        st.pump(&sink, &tx);
        let req = st.active_req.clone().unwrap();
        assert_eq!((req.app_id, &req.library), (2, &new));
        // Its drive isn't there.
        st.update_rules.hours = None;
        (st.active, st.active_req) = (None, None);
        std::fs::rename(&new, new.with_extension("away")).unwrap();
        st.keep_update_hours(22, &sink, &tx);
        assert_eq!((st.active.is_none(), st.queue.len(), st.queue[0].fetched), (true, 1, (40, 100)));
        std::fs::rename(new.with_extension("away"), &new).unwrap();
        // Uninstalled, and then installed again elsewhere.
        std::fs::remove_file(new.join("steamapps/appmanifest_1.acf")).unwrap();
        st.add_download(crate::download::InstallRequest { auto: false, ..auto(1) });
        assert_eq!((st.queue.len(), &st.queue[0].library, st.queue[0].fetched), (1, &old, (0, 0)));
        let _ = (std::fs::remove_dir_all(&old), std::fs::remove_dir_all(&new));
    }

    /// The player chooses another version, or one more DLC, while the game
    /// waits in the queue or downloads.
    #[tokio::test]
    async fn a_new_choice_takes_the_place_of_the_old_one() {
        use crate::download::{InstallRequest, SET_ASIDE};
        use std::sync::atomic::Ordering::Relaxed;
        let sink: crate::Sink = std::sync::Arc::new(|_| {});
        let depot = |id, dlc_app| model::DepotInfo { id, dlc_app, manifests: vec![("public".into(), 1, 1)], ..Default::default() };
        let ask = |branch: &str, add: &[u32], skip: &[u32]| InstallRequest { app_id: 9, library: "/no/such".into(), branch: branch.into(), add_dlc: add.into(), skip_dlc: skip.into(), ..Default::default() };
        let mut st = session(&net::Connection::loopback().0, 76561198000000126, 76561198000000999);
        st.apps.insert(9, model::OwnedApp { depots: vec![depot(10, None), depot(71, Some(71)), depot(72, Some(72))], ..app(9, "Nine") });
        st.apps.extend([71, 72].map(|id| (id, app(id, "Pack"))));

        // It waits behind another game, after it had begun.
        st.add_download(InstallRequest { fetched: (6, 10), fresh: true, ..ask("beta", &[71], &[]) });
        st.queue.push_front(InstallRequest { app_id: 5, ..Default::default() });
        st.add_download(InstallRequest { library: "/elsewhere".into(), ..ask("beta", &[71, 72], &[]) });
        let now = &st.queue[1];
        assert_eq!((ids(&st.queue), &now.add_dlc[..]), (vec![5, 9], &[71, 72][..]));
        assert_eq!((now.fetched, now.fresh, now.library.to_str(), now.recheck), ((6, 10), true, Some("/no/such"), false));
        st.add_download(ask("public", &[71, 72], &[]));
        assert_eq!((st.queue.len(), st.queue[1].branch.as_str(), st.queue[1].recheck), (2, "public", true), "files of the beta may be there");

        // It downloads: the same again is nothing new.
        let run = |st: &mut super::Online, req: InstallRequest| {
            let progress = std::sync::Arc::new(depot::Progress::default());
            (st.active, st.active_req, st.queue) = (Some((9, progress.clone())), Some(req), q(&[5]));
            progress
        };
        let p = run(&mut st, ask("public", &[71], &[]));
        st.add_download(ask("public", &[71], &[]));
        assert!(!p.cancel.load(Relaxed) && ids(&st.queue) == [5]);
        // One more DLC: it stops, keeps its files and goes on first.
        st.add_download(ask("public", &[71, 72], &[]));
        assert!(p.cancel.load(Relaxed) && p.set_aside.load(Relaxed) && st.active_req.is_none());
        assert_eq!((ids(&st.queue), st.queue[0].recheck), (vec![9, 5], false));
        assert_eq!(p.next.lock().unwrap().clone(), Some([10, 71, 72].into()));
        // The first one is turned off before that has stopped.
        st.add_download(ask("public", &[72], &[71]));
        assert_eq!((ids(&st.queue), st.queue[0].recheck), (vec![9, 5], true));
        assert_eq!(p.next.lock().unwrap().clone(), Some([10, 72].into()));
        st.download_ended(9, Err(SET_ASIDE.into()));
        assert_eq!(ids(&st.queue), [9, 5]);
        // Also when the old choice got to its end before it could stop.
        run(&mut st, ask("beta", &[], &[]));
        st.add_download(ask("public", &[], &[]));
        st.download_ended(9, Ok(String::new()));
        assert_eq!(ids(&st.queue), [9, 5]);
        // One that the player has cancelled is cleaned up, not kept.
        let p = run(&mut st, ask("beta", &[], &[]));
        st.cancel_download(9, &sink);
        st.add_download(ask("beta", &[], &[]));
        st.add_download(ask("public", &[], &[]));
        assert!(!p.set_aside.load(Relaxed) && ids(&st.queue) == [5, 9]);
    }

    /// A library folder with the unfinished files of game 9.
    fn begun(name: &str, folder: &str) -> (std::path::PathBuf, std::path::PathBuf) {
        let top = std::env::temp_dir().join(format!("sir-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&top);
        let game = top.join("steamapps/common").join(folder);
        std::fs::create_dir_all(&game).unwrap();
        std::fs::write(game.join("save.dat"), "mine").unwrap();
        std::fs::write(game.join("big.pak.sirpart"), "half").unwrap();
        (top, game)
    }

    fn app(id: u32, name: &str) -> model::OwnedApp {
        model::OwnedApp { app_id: id, name: name.into(), ..Default::default() }
    }

    #[tokio::test]
    async fn an_update_never_counts_as_a_new_install() {
        let (top, game) = begun("fresh", "Game_ Two");
        let sink: crate::Sink = std::sync::Arc::new(|_| {});
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let fresh = |st: &mut super::Online| {
            (st.apps_fresh, st.active) = (true, None);
            st.apps.insert(9, app(9, "Game: Two"));
            st.queue = q(&[9]);
            st.queue[0].library = top.clone();
            st.pump(&sink, &tx);
            st.active_req.as_ref().unwrap().fresh
        };
        let mut st = session(&net::Connection::loopback().0, 76561198000000124, 76561198000000999);
        assert!(!fresh(&mut st), "the folder has another name than the game");
        std::fs::remove_dir_all(&game).unwrap();
        assert!(fresh(&mut st));
        let _ = std::fs::remove_dir_all(&top);
    }

    /// What was set aside goes with its place in the queue.
    #[tokio::test]
    async fn a_download_taken_out_of_the_queue_leaves_nothing_behind() {
        use std::sync::atomic::Ordering::Relaxed;
        let sink: crate::Sink = std::sync::Arc::new(|_| {});
        // Whether the folder was the download's own, whether the official client has
        // installed the game since, and whether a save is in it, which always stays.
        for (id, fresh, installed, saved) in [(990_001, true, false, false), (990_002, false, false, true), (990_003, true, true, true), (990_004, true, false, true)] {
            let (top, game) = begun(&format!("left-{id}"), "Nine");
            if !saved {
                std::fs::remove_file(game.join("save.dat")).unwrap();
            }
            let mut st = session(&net::Connection::loopback().0, 76561198000000125, 76561198000000999);
            st.apps.insert(id, app(id, "Nine"));
            // It makes room, and is removed before it has stopped.
            let progress = std::sync::Arc::new(depot::Progress::default());
            progress.fetched_before.store(6, Relaxed);
            progress.download_total.store(4, Relaxed);
            st.active = Some((id, progress.clone()));
            st.active_req = Some(crate::download::InstallRequest { app_id: id, library: top.clone(), fresh, ..Default::default() });
            st.queue = q(&[5]);
            st.start_download(5, &sink);
            assert_eq!(st.queue[1].fetched, (6, 10));
            if installed {
                std::fs::write(top.join(format!("steamapps/appmanifest_{id}.acf")), "").unwrap();
            }
            st.cancel_download(id, &sink);
            assert_eq!(ids(&st.queue), [5]);
            let busy = || crate::tools::changing(id).is_some();
            tokio::time::sleep(std::time::Duration::from_millis(120)).await;
            assert!(busy() && game.join("big.pak.sirpart").exists(), "it still writes");
            progress.ended.store(true, Relaxed);
            for _ in 0..200 {
                if !busy() { break; }
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
            assert_eq!(std::fs::read_dir(&game).map_or(0, Iterator::count), usize::from(saved), "{id}");
            assert_eq!((game.exists(), game.join("save.dat").exists()), (saved, saved));
            let _ = std::fs::remove_dir_all(&top);
        }
    }

    /// A failed download can be tried again. Its files go when it is taken off the list.
    #[tokio::test]
    async fn a_failed_download_goes_with_its_row() {
        let sink: crate::Sink = std::sync::Arc::new(|_| {});
        let failed = |id: u32, name: &str, fresh: bool| {
            let (top, game) = begun(name, "Nine");
            let mut st = session(&net::Connection::loopback().0, 76561198000000126, 76561198000000999);
            st.apps.insert(id, app(id, "Nine"));
            let req = crate::download::InstallRequest { app_id: id, library: top.clone(), steam_root: top.clone(), fresh, ..Default::default() };
            (st.active, st.active_req) = (Some((id, Default::default())), Some(req.clone()));
            st.download_ended(id, Err("disk error".into()));
            assert!(st.active.is_none() && game.join("big.pak.sirpart").exists());
            (st, req, top, game)
        };
        let settled = async |id| {
            for _ in 0..200 {
                if crate::tools::changing(id).is_none() { break; }
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
        };
        let (mut st, req, top, game) = failed(990_011, "failed", true);
        st.add_download(req);
        assert!(st.failed.is_empty() && game.join("save.dat").exists(), "tried again");
        let _ = std::fs::remove_dir_all(&top);

        // The folder of a new install goes, one that was there or has other files in it stays.
        for (id, fresh, saved) in [(990_012, true, false), (990_013, false, false), (990_014, true, true)] {
            let (mut st, _, top, game) = failed(id, &format!("failed-{id}"), fresh);
            if !saved {
                std::fs::remove_file(game.join("save.dat")).unwrap();
            }
            st.take_off(&[5, id]);
            settled(id).await;
            assert_eq!((game.exists(), game.join("big.pak.sirpart").exists(), st.failed.len()), (!fresh || saved, false, 0));
            let _ = std::fs::remove_dir_all(&top);
        }

        // A cancelled one has cleaned up after itself.
        let mut st = session(&net::Connection::loopback().0, 76561198000000127, 76561198000000999);
        let progress = depot::Progress::default();
        progress.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
        (st.active, st.active_req) = (Some((9, progress.into())), Some(crate::download::InstallRequest { app_id: 9, ..Default::default() }));
        st.cancel_download(9, &sink);
        st.download_ended(9, Err("Cancelled".into()));
        assert!(st.failed.is_empty());
    }

    /// Tools of an invented Steam folder, and games that run with them. The
    /// ids are made up: [`crate::tools::changing`] is shared by all tests.
    #[cfg(target_os = "linux")]
    mod tools {
        use super::session;
        use crate::tools::{Changing, DOWNLOADING, Tool, UNINSTALLING, request};
        use crate::{Event, Sink};
        use model::{AppId, DepotInfo, LaunchOption, OwnedApp};
        use std::path::PathBuf;
        use std::sync::{Arc, Mutex};

        const REDIST: AppId = local::REDISTRIBUTABLES;

        struct Steam {
            root: PathBuf,
            st: super::super::Online,
            proton: AppId,
            runtime: AppId,
        }

        impl Drop for Steam {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.root);
            }
        }

        fn app(app_id: AppId, name: &str, kind: &str) -> OwnedApp {
            let depots = vec![DepotInfo { id: app_id + 1, manifests: vec![("public".into(), 1, 10)], ..Default::default() }];
            OwnedApp { app_id, name: name.into(), kind: kind.into(), depots, ..Default::default() }
        }

        /// Proton 11 without its runtime. `ids`: the first of ten free ones.
        fn steam(ids: AppId) -> Steam {
            let root = std::env::temp_dir().join(format!("sir-session-tools-{ids}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            let mut st = session(&net::Connection::loopback().0, 76561198000000123, 76561198000000999);
            st.running.clear();
            st.apps_fresh = true;
            let (proton, runtime) = (ids, ids + 2);
            let tool = |app_id, name: &str, runtime| Tool { app_id, name: name.into(), display: name.into(), proton: runtime != 0, runtime: Some(runtime).filter(|r| *r != 0), ..Default::default() };
            st.tools = vec![tool(proton, "proton_11", runtime), tool(runtime, "steamlinuxruntime_4", 0)];
            for a in [app(proton, "Proton 11.0", "tool"), app(runtime, "Steam Linux Runtime 4.0", "tool"), app(REDIST, "Steamworks Common Redistributables", "tool")] {
                st.apps.insert(a.app_id, a);
            }
            let steam = Steam { root, st, proton, runtime };
            steam.install(proton, "Proton 11.0", "");
            steam.file("common/Proton 11.0/proton", "");
            steam.file("common/Proton 11.0/toolmanifest.vdf", &format!(r#""manifest" {{ "require_tool_appid" "{runtime}" }}"#));
            steam
        }

        impl Steam {
            fn file(&self, path: &str, text: &str) {
                let path = self.root.join("steamapps").join(path);
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                std::fs::write(path, text).unwrap();
            }

            fn install(&self, app_id: AppId, name: &str, more: &str) {
                std::fs::create_dir_all(self.root.join("steamapps/common").join(name)).unwrap();
                self.file(&format!("appmanifest_{app_id}.acf"), &format!(r#""AppState" {{ "appid" "{app_id}" "name" "{name}" "installdir" "{name}" "StateFlags" "4" "buildid" "1" {more} }}"#));
            }

            /// A Windows game that names some of the redistributables.
            fn game(&mut self, app_id: AppId, shared: &[u32]) -> AppId {
                self.file(&format!("common/Game {app_id}/game.exe"), "MZ");
                let shared = shared.iter().map(|&id| DepotInfo { id, shared_install: true, from_app: Some(REDIST), ..Default::default() }).collect();
                let launch = vec![LaunchOption { executable: "game.exe".into(), os_list: "windows".into(), ..Default::default() }];
                self.st.apps.insert(app_id, OwnedApp { launch, depots: shared, ..app(app_id, "Game", "game") });
                app_id
            }

            /// What Play does: "starts", what it is refused with, or what it
            /// asks for.
            fn play(&self, app_id: AppId) -> String {
                let dir = self.root.join(format!("steamapps/common/Game {app_id}"));
                match self.st.waits_for_tools_in(&self.root, &self.st.apps[&app_id], &dir, &Default::default(), false) {
                    None => "starts".into(),
                    Some(Event::StoreError(why)) => why,
                    Some(Event::ToolsMissing { missing, .. }) => {
                        let items: Vec<_> = missing.items.iter().map(|i| i.app_id).collect();
                        format!("{items:?}{}{}", if missing.optional { " optional" } else { "" }, if missing.coming { " coming" } else { "" })
                    }
                    Some(_) => unreachable!(),
                }
            }
        }

        fn events() -> (Sink, Arc<Mutex<Vec<Event>>>) {
            let seen: Arc<Mutex<Vec<Event>>> = Default::default();
            let log = seen.clone();
            (Arc::new(move |e| log.lock().unwrap().push(e)), seen)
        }

        fn paused() -> Arc<depot::Progress> {
            let p = depot::Progress::default();
            p.paused.store(true, std::sync::atomic::Ordering::Relaxed);
            Arc::new(p)
        }

        #[tokio::test]
        async fn only_a_change_to_what_a_game_runs_with_holds_it_up() {
            let mut s = steam(4_100_000_000);
            let (proton, runtime) = (s.proton, s.runtime);
            let game = s.game(4_100_000_004, &[]);
            let missing = format!("[{runtime}] optional");
            assert_eq!(s.play(game), missing);
            // The runtime waits behind another game, or is paused: a choice.
            s.st.active = Some((570, Default::default()));
            s.st.queue.push_back(request(runtime, &s.root, vec![]));
            assert_eq!(s.play(game), format!("{missing} coming"));
            s.st.queue.clear();
            s.st.active = Some((runtime, paused()));
            assert_eq!(s.play(game), format!("{missing} coming"));
            // It was answered: "Start without them".
            s.st.without_tools.insert(game);
            assert_eq!(s.play(game), "starts");
            s.st.active = Some((runtime, Default::default()));
            let change = Changing::start(runtime, DOWNLOADING);
            assert_eq!(s.play(game), "starts", "nothing of it is installed yet");
            drop(change);
            // An update of the installed Proton, or its removal.
            for why in [DOWNLOADING, UNINSTALLING] {
                let change = Changing::start(proton, why);
                assert_eq!(s.play(game), why);
                drop(change);
            }
            assert_eq!(s.play(game), "starts");
            // Nothing can start it without a Proton.
            std::fs::remove_dir_all(s.root.join("steamapps/common/Proton 11.0")).unwrap();
            s.st.tools[0].name = "proton-stable".into();
            assert_eq!(s.play(game), format!("[{proton}, {runtime}]"), "one of them is still to be asked for");
            s.st.queue.push_back(request(proton, &s.root, vec![]));
            assert_eq!(s.play(game), DOWNLOADING);
        }

        /// The only test that says that the redistributables are changing.
        #[tokio::test]
        async fn redistributables_hold_up_the_games_that_still_set_them_up() {
            let mut s = steam(4_100_000_010);
            s.install(s.runtime, "Steam Linux Runtime 4.0", "");
            s.install(REDIST, "Steamworks Shared", r#""InstalledDepots" { "228988" { "manifest" "7" } } "InstallScripts" { "228988" "2019\\installscript.vdf" }"#);
            let acf = s.root.join("steamapps/appmanifest_228980.acf");
            let text = std::fs::read_to_string(&acf).unwrap().replace(r#""name" "Steamworks Shared""#, r#""name" "Steamworks Common Redistributables""#);
            std::fs::write(&acf, text).unwrap();
            s.file("common/Steamworks Shared/2019/setup.exe", "MZ");
            s.file("common/Steamworks Shared/2019/installscript.vdf", r#""InstallScript" { "Run Process" { "x64" { "process 1" "%INSTALLDIR%\\2019\\setup.exe" } } }"#);
            let (plain, needs) = (s.game(4_100_000_014, &[]), s.game(4_100_000_015, &[228988]));
            let _change = Changing::start(REDIST, DOWNLOADING);
            s.st.active = Some((REDIST, Default::default()));
            assert_eq!(s.play(plain), "starts", "they download for another game");
            assert_eq!(s.play(needs), DOWNLOADING);
            s.st.active = Some((REDIST, paused()));
            assert_eq!(s.play(needs), "starts");
            s.st.active = Some((REDIST, Default::default()));
            s.st.without_tools.insert(needs);
            assert_eq!(s.play(needs), "starts");
        }

        #[tokio::test]
        async fn a_refused_tool_does_not_free_the_place_of_another_download() {
            let mut s = steam(4_100_000_020);
            let (sink, seen) = events();
            let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
            // One that this account doesn't have, one that Steam has started
            // to update and one more.
            s.file(&format!("downloading/{}/part", s.proton), "");
            for id in [4_100_000_029, s.proton, s.runtime] {
                s.st.queue.push_back(request(id, &s.root, vec![]));
            }
            s.st.tools.push(Tool { app_id: 4_100_000_029, ..Default::default() });
            s.st.pump(&sink, &tx);
            assert!(seen.lock().unwrap().iter().any(|e| matches!(e, Event::DownloadFinished { app_id: 4_100_000_029, result: Err(why) } if why == crate::tools::REFUSED)));
            assert_eq!(s.st.active.as_ref().map(|a| a.0), Some(s.proton), "the refused one took no place");
            // Every result belongs to the download that has the place.
            let (app_id, result) = rx.recv().await.unwrap();
            assert_eq!(app_id, s.proton);
            assert!(result.unwrap_err().contains("has started to update"));
            assert!(rx.try_recv().is_err() && s.st.queue.len() == 1);
        }

        #[tokio::test]
        async fn a_tool_moves_while_no_game_uses_it() {
            let mut s = steam(4_100_000_070);
            let to = s.root.join("other");
            std::fs::create_dir_all(to.join("steamapps")).unwrap();
            // What a container left, with the full path of its runtime.
            s.install(s.runtime, "Steam Linux Runtime 4.0", "");
            let old = s.root.join("steamapps/common/Steam Linux Runtime 4.0");
            s.file("common/Steam Linux Runtime 4.0/run", "#!/bin/sh");
            s.file("common/Steam Linux Runtime 4.0/var/.ref", "");
            s.file("common/Steam Linux Runtime 4.0/var/tmp-1/usr/lib/a", "");
            std::os::unix::fs::symlink(old.join("run"), old.join("var/tmp-1/run")).unwrap();
            let ask = async |s: &Steam, app_id, playing| {
                let (log, seen) = events();
                let before = seen.clone();
                let sink: Sink = Arc::new(move |e| {
                    if before.lock().unwrap().is_empty() && matches!(e, Event::MoveProgress { .. }) {
                        assert_eq!(crate::tools::changing(app_id), Some(crate::tools::MOVING), "no game starts with it meanwhile");
                    }
                    log(e);
                });
                let tool = local::installed_in(&s.root, app_id).unwrap();
                let left = super::super::handle_storage_command(crate::Command::MoveGame { game: tool, dest_library: to.clone() }, &s.st.storage, |_| false, |_| false, |_| false, playing, &sink);
                assert!(left.is_none());
                for _ in 0..200 {
                    if let Some(Event::MoveFinished { result, .. }) = seen.lock().unwrap().iter().find(|e| matches!(e, Event::MoveFinished { .. })) {
                        return result.as_ref().map(|r| r.left_behind.len()).map_err(String::clone);
                    }
                    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
                }
                panic!("the move doesn't end");
            };
            assert_eq!(ask(&s, s.runtime, true).await.unwrap_err(), "Close your game first: it may be using this tool.");
            assert!(old.join("var/tmp-1/run").exists());
            s.install(REDIST, "Steamworks Shared", "");
            assert!(ask(&s, REDIST, false).await.unwrap_err().contains("its own folder"));

            assert_eq!(ask(&s, s.runtime, false).await, Ok(0));
            let new = to.join("steamapps/common/Steam Linux Runtime 4.0");
            assert!(new.join("run").exists() && new.join("var/.ref").exists() && !new.join("var/tmp-1").exists() && !old.exists());
            assert!(crate::tools::changing(s.runtime).is_none());
        }

        /// What a command about files ends with.
        async fn ended(s: &Steam, command: crate::Command, running: bool) -> Vec<Event> {
            let (sink, seen) = events();
            assert!(super::super::handle_storage_command(command, &s.st.storage, |_| running, |_| false, |_| false, false, &sink).is_none());
            for _ in 0..200 {
                if seen.lock().unwrap().iter().any(|e| matches!(e, Event::MoveFinished { .. } | Event::SavesBrought { .. })) && s.st.storage.lock().unwrap().moving.is_empty() {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
            let seen = std::mem::take(&mut *seen.lock().unwrap());
            seen.into_iter().filter(|e| !matches!(e, Event::MoveProgress { .. })).collect()
        }

        #[tokio::test]
        async fn saves_of_an_earlier_library_are_offered_and_brought() {
            let mut s = steam(4_100_000_050);
            let id = s.game(4_100_000_059, &[]);
            s.install(id, &format!("Game {id}"), "");
            let (old, dir) = (s.root.join("old"), s.root.join(format!("steamapps/common/Game {id}")));
            let prefix = format!("steamapps/compatdata/{id}/pfx/user.reg");
            std::fs::create_dir_all(old.join(&prefix).parent().unwrap()).unwrap();
            std::fs::write(old.join(&prefix), "level 7").unwrap();
            let found = |s: &Steam| super::super::saves_elsewhere_in(&s.root, &[s.root.clone(), old.clone()], &s.st.apps[&id], &dir);
            assert_eq!(found(&s).as_ref(), Some(&old));
            let bring = || crate::Command::BringSaves { app_id: id, install_dir: dir.clone(), from: old.clone(), args: crate::LaunchArgs::user("-novid") };
            let refused = ended(&s, bring(), true).await;
            assert!(matches!(&refused[..], [Event::MoveFinished { result: Err(_), .. }, Event::LaunchCancelled { .. }]) && old.join(&prefix).exists());
            let brought = ended(&s, bring(), false).await;
            assert!(matches!(&brought[..], [Event::SavesBrought { app_id, args, .. }] if *app_id == id && args.user == "-novid"));
            assert_eq!((std::fs::read(s.root.join(&prefix)).unwrap(), old.join(&prefix).exists(), found(&s)), (b"level 7".to_vec(), false, None));
        }

        #[tokio::test]
        async fn a_move_that_was_cut_off_is_settled_at_the_start() {
            let s = steam(4_100_000_060);
            let to = s.root.join("other");
            std::fs::create_dir_all(to.join("steamapps/common")).unwrap();
            let app = s.proton;
            s.file(&format!(".aurora-move-{app}-5.json"), &format!(r#"{{"app_id":{app},"to":{to:?},"folder":"Proton 11.0","tag":"5","pieces":[{{"kind":"common","copied":null}}],"prefix_stayed":false,"other_prefix":false}}"#));
            // The computer stopped after the folder had gone and before its record followed.
            std::fs::rename(s.root.join("steamapps/common/Proton 11.0"), to.join("steamapps/common/Proton 11.0")).unwrap();
            // Before anybody has signed in.
            let (commands, waiting) = tokio::sync::mpsc::unbounded_channel();
            let (sink, told) = events();
            commands.send(crate::Command::SettleMoves { libraries: vec![s.root.clone(), to.clone()] }).unwrap();
            drop(commands);
            super::super::run(waiting, sink).await;
            for _ in 0..200 {
                if !told.lock().unwrap().is_empty() {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
            let still = format!("Moving Proton 11.0 was cut off. The game is still in {}.", s.root.display());
            assert!(matches!(&told.lock().unwrap()[..], [Event::MoveFinished { result: Err(why), .. }] if *why == still));
            assert!(s.root.join("steamapps/common/Proton 11.0/proton").exists() && !to.join("steamapps/common/Proton 11.0").exists());
        }

        #[tokio::test]
        async fn the_update_of_a_tool_waits_until_no_game_can_use_it() {
            let mut s = steam(4_100_000_040);
            let (sink, _) = events();
            let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
            let (root, proton) = (s.root.clone(), s.proton);
            let update = || crate::download::InstallRequest { auto: true, ..request(proton, &root, vec![]) };
            let build = |s: &mut Steam, id| s.st.apps.get_mut(&proton).unwrap().branches = vec![model::Branch { name: "public".into(), build_id: id, ..Default::default() }];
            build(&mut s, 2);
            s.st.update_rules.beside = true;
            s.st.running.insert(570, 1);
            s.st.queue = [update()].into();
            s.st.pump(&sink, &tx);
            assert_eq!((s.st.active.is_none(), s.st.queue.len()), (true, 1));
            s.st.running.clear();
            s.st.pump(&sink, &tx);
            assert_eq!(s.st.active.as_ref().map(|a| a.0), Some(proton));
            // The official client has done it since, also while a game runs.
            (s.st.active, s.st.active_req, s.st.queue) = (None, None, [update()].into());
            s.st.running.insert(570, 1);
            build(&mut s, 1);
            s.st.keep_update_hours(12, &sink, &tx);
            assert!(s.st.active.is_none() && s.st.queue.is_empty());
        }

        #[tokio::test]
        async fn a_tool_is_only_removed_when_nothing_uses_it() {
            let mut s = steam(4_100_000_030);
            let (sink, seen) = events();
            let tool = local::installed_tools(std::slice::from_ref(&s.root)).pop().unwrap();
            let remove = async |s: &Steam| {
                s.st.remove_tool(tool.clone(), &sink);
                loop {
                    if let Some(Event::ToolRemoved { app_id, result }) = seen.lock().unwrap().pop() {
                        assert_eq!((app_id, crate::tools::changing(app_id)), (s.proton, None));
                        return result.is_ok();
                    }
                    tokio::time::sleep(std::time::Duration::from_millis(10)).await;
                }
            };
            s.st.running.insert(570, 1);
            assert!(!remove(&s).await);
            s.st.running.clear();
            // Its prefix is being set up or its install script runs.
            s.st.preparing.insert(570);
            assert!(!remove(&s).await);
            s.st.preparing.clear();
            s.st.shader_jobs.insert(570, Default::default());
            assert!(!remove(&s).await);
            s.st.shader_jobs.clear();
            s.st.queue.push_back(request(s.proton, &s.root, vec![]));
            assert!(!remove(&s).await);
            s.st.queue.clear();
            assert!(tool.install_dir.exists());
            assert!(remove(&s).await && !tool.install_dir.exists());
        }
    }

    #[tokio::test]
    async fn dlc_are_loaded_once_the_currency_is_known() {
        use crate::game_page::Block;
        let mut st = session(&net::Connection::loopback().0, 76561198000000123, 76561198000000999);
        let sink: crate::Sink = std::sync::Arc::new(|_| {});
        let due = |st: &super::Online, app_id, block| st.pages.due(app_id, block, std::time::Instant::now());
        st.load_game_page(620, "english".into(), &sink);
        assert!(!due(&st, 620, Block::Friends) && due(&st, 620, Block::Dlc), "the country isn't known yet");

        st.country = "US".into();
        st.load_game_page(440, "english".into(), &sink);
        assert!(!due(&st, 440, Block::Dlc));
        let wallet = proto::CMsgClientWalletInfoUpdate { has_wallet: Some(true), currency: Some(3), ..Default::default() };
        let raw = net::Packet::encode(net::emsg::CLIENT_WALLET_INFO_UPDATE, &proto::CMsgProtoBufHeader::default(), &wallet);
        let (apps_tx, _apps_rx) = tokio::sync::mpsc::unbounded_channel();
        for (again, why) in [(true, "euros"), (false, "only the balance changed")] {
            st.handle(net::Packet::decode(&raw).unwrap().unwrap(), &sink, &apps_tx).unwrap();
            assert_eq!((due(&st, 440, Block::Dlc), due(&st, 440, Block::Friends)), (again, false), "{why}");
        }
    }

    #[test]
    fn a_product_key_is_read_out_of_its_struct() {
        let answer = |code: u32, text: &str| [&440u32.to_le_bytes(), &code.to_le_bytes(), &(text.len() as u32).to_le_bytes(), text.as_bytes()].concat();
        assert_eq!(super::cd_key(&answer(1, "AAAA-BBBB\0")), Some((440, Ok(model::Secret("AAAA-BBBB".into())))));
        assert!(matches!(super::cd_key(&answer(2, "")), Some((440, Err(_)))));
        assert!(matches!(super::cd_key(&answer(1, "\0")), Some((440, Err(_)))));
        // Shorter than it says.
        assert_eq!(super::cd_key(&answer(1, "AAAA-BBBB\0")[..15]), None);
        assert_eq!(super::cd_key(&[1, 0]), None);
    }

    /// Hands the session a packet from Steam.
    fn receive(st: &mut super::Online, kind: u32, body: &impl proto::Message, sink: &crate::Sink) {
        let raw = net::Packet::encode(kind, &proto::CMsgProtoBufHeader::default(), body);
        st.handle(net::Packet::decode(&raw).unwrap().unwrap(), sink, &tokio::sync::mpsc::unbounded_channel().0).unwrap();
    }

    #[tokio::test]
    async fn a_game_that_was_given_up_stays_out_of_the_library() {
        let license = |package_id, flags| proto::c_msg_client_license_list::License { package_id: Some(package_id), flags: Some(flags), ..Default::default() };
        // 8 was canceled by the user, 9 has expired; 0x1 is a license that renews itself.
        let list = proto::CMsgClientLicenseList { eresult: Some(1), licenses: vec![license(7, 0x1), license(8, 0x10), license(9, 0x8)] };
        let state = std::sync::Arc::new(std::sync::Mutex::new(crate::State::default()));
        let sink: crate::Sink = std::sync::Arc::new({
            let state = state.clone();
            move |e| state.lock().unwrap().apply(&e)
        });
        let mut st = session(&net::Connection::loopback().0, 76561198000000123, 76561198000000999);
        // Steam has said yes, and a refresh still goes by the licenses from before.
        st.gone.lock().unwrap().insert(440);
        let library = || [440, 620].map(|app_id| model::OwnedApp { app_id, ..Default::default() }).to_vec();
        let left = |st: &super::Online| {
            let mut apps = library();
            st.leave_out_gone(&mut apps);
            apps.iter().map(|a| a.app_id).collect::<Vec<_>>()
        };
        assert_eq!(left(&st), [620]);
        receive(&mut st, net::emsg::CLIENT_LICENSE_LIST, &list, &sink);
        assert_eq!(st.licenses.iter().map(|l| l.package_id).collect::<Vec<_>>(), [7]);
        assert_eq!(state.lock().unwrap().packages, [7].into());
        assert_eq!(left(&st), [440, 620], "added again, it is there again");
    }

    #[tokio::test]
    async fn a_friend_in_a_lobby_can_be_joined() {
        let (conn, mut sent) = net::Connection::loopback();
        let mut st = session(&conn, 76561198000000123, 76561198000000999);
        let sink: crate::Sink = std::sync::Arc::new(|_| {});
        let new = 76561198000000777;
        let friend = proto::c_msg_client_friends_list::Friend { ulfriendid: Some(new), efriendrelationship: Some(3) };
        receive(&mut st, net::emsg::CLIENT_FRIENDS_LIST, &proto::CMsgClientFriendsList { friends: vec![friend], ..Default::default() }, &sink);
        let asked: proto::CMsgClientRequestFriendData = net::Packet::decode(&sent.try_recv().unwrap()).unwrap().unwrap().body().unwrap();
        // The query port, the source and the game data: without them there is no lobby.
        assert_eq!((asked.friends.contains(&new), asked.persona_state_requested() & (4 | 8 | 512)), (true, 4 | 8 | 512));

        let friend = proto::c_msg_client_persona_state::Friend { friendid: Some(new), persona_state: Some(1), game_played_app_id: Some(526870), game_lobby_id: Some(109775242473528898), ..Default::default() };
        receive(&mut st, net::emsg::CLIENT_PERSONA_STATE, &proto::CMsgClientPersonaState { friends: vec![friend], ..Default::default() }, &sink);
        assert_eq!(st.personas[&new].join_args().as_deref(), Some("+connect_lobby 109775242473528898"));
    }

    #[tokio::test]
    async fn groups_stay_out_of_the_friends_and_those_that_invite_are_asked_about() {
        use crate::community_actions::ClanRelationship as Clan;
        let (me, person, member, inviting) = (76561198000000123, 76561198000000777, 103582791429521412, 103582791429521413);
        let (conn, mut sent) = net::Connection::loopback();
        let mut st = session(&conn, me, 76561198000000999);
        let state = std::sync::Arc::new(std::sync::Mutex::new(crate::State::default()));
        let sink: crate::Sink = std::sync::Arc::new({
            let state = state.clone();
            move |e| state.lock().unwrap().apply(&e)
        });
        let list = |full: bool, all: &[(u64, u32)]| proto::CMsgClientFriendsList {
            bincremental: Some(!full),
            friends: all.iter().map(|(id, rel)| proto::c_msg_client_friends_list::Friend { ulfriendid: Some(*id), efriendrelationship: Some(*rel) }).collect(),
            ..Default::default()
        };
        receive(&mut st, net::emsg::CLIENT_FRIENDS_LIST, &list(true, &[(person, 3), (member, 3), (inviting, 2)]), &sink);
        assert_eq!(st.friends.keys().collect::<Vec<_>>(), [&person]);
        assert_eq!(state.lock().unwrap().friend_list().len(), 1);
        assert_eq!(state.lock().unwrap().clans, [(member, Clan::Member), (inviting, Clan::Invited)].into());
        // Only the group that invites is asked about: its name and picture, its numbers.
        let mut next = || net::Packet::decode(&sent.try_recv().unwrap()).unwrap().unwrap();
        let ask: proto::CMsgClientRequestFriendData = next().body().unwrap();
        assert_eq!((ask.friends, ask.persona_state_requested), (vec![inviting], Some(super::CLAN_FLAGS)));
        assert_eq!(next().body::<proto::CMsgClientGetClanActivityCounts>().unwrap().steamid_clans, [inviting]);
        assert_eq!(next().body::<proto::CMsgClientRequestFriendData>().unwrap().friends, [person]);

        let named = proto::c_msg_client_persona_state::Friend { friendid: Some(inviting), player_name: Some("Night Owls".into()), avatar_hash: Some(vec![0xab; 20]), ..Default::default() };
        receive(&mut st, net::emsg::CLIENT_PERSONA_STATE, &proto::CMsgClientPersonaState { friends: vec![named], ..Default::default() }, &sink);
        let counts = proto::c_msg_client_clan_state::UserCounts { members: Some(40), online: Some(7), in_game: Some(2), ..Default::default() };
        receive(&mut st, net::emsg::CLIENT_CLAN_STATE, &proto::CMsgClientClanState { steamid_clan: Some(inviting), user_counts: Some(counts), ..Default::default() }, &sink);
        let got = state.lock().unwrap().clone();
        assert_eq!((got.persona(inviting).name.as_str(), got.clan_counts[&inviting]), ("Night Owls", (40, 7, 2)));
        // A change names only what changed: the invitation was taken, the other group left.
        receive(&mut st, net::emsg::CLIENT_FRIENDS_LIST, &list(false, &[(inviting, 3), (member, 0)]), &sink);
        assert_eq!(state.lock().unwrap().clans, [(inviting, Clan::Member)].into());
        assert_eq!(st.friends.len(), 1);
    }

    #[tokio::test]
    async fn the_chat_of_a_group_is_asked_for_once_at_a_time() {
        let (conn, mut sent) = net::Connection::loopback();
        let st = session(&conn, 76561198000000123, 76561198000000777);
        let sink: crate::Sink = std::sync::Arc::new(|_| {});
        for clan in [103582791429521412, 103582791429521412, 103582791429521413] {
            st.join_clan_chat(clan, &sink);
        }
        let mut asked = Vec::new();
        for _ in 0..2 {
            let packet = net::Packet::decode(&sent.recv().await.unwrap()).unwrap().unwrap();
            asked.push(packet.body::<proto::CClanChatRoomsGetClanChatRoomInfoRequest>().unwrap().steamid());
        }
        asked.sort_unstable();
        assert_eq!(asked, [103582791429521412, 103582791429521413]);
        tokio::task::yield_now().await;
        assert!(sent.try_recv().is_err());
        // Once there is an answer, here an error, it can be asked for again.
        let (gone, _) = net::Connection::loopback();
        let st = session(&gone, 76561198000000123, 76561198000000777);
        st.join_clan_chat(103582791429521412, &sink);
        while !st.clan_chats.lock().unwrap().is_empty() {
            tokio::task::yield_now().await;
        }
    }

    #[tokio::test]
    async fn games_see_what_their_friends_play() {
        use crate::ipc::protocol::GameEvent;
        let (me, friend) = (76561198000000123, 76561198000000999);
        let mut st = session(&net::Connection::loopback().0, me, friend);
        let sink: crate::Sink = std::sync::Arc::new(|_| {});
        let game = st.ipc.register(526870);
        let state = |id| proto::c_msg_client_persona_state::Friend {
            friendid: Some(id),
            persona_state: Some(1),
            player_name: Some("Nova".into()),
            game_played_app_id: Some(526870),
            game_server_ip: Some(0x0A00_0001),
            game_server_port: Some(7777),
            query_port: Some(15777),
            game_lobby_id: Some(42),
            rich_presence: vec![proto::c_msg_client_persona_state::friend::Kv { key: Some("connect".into()), value: Some("+connect_lobby 42".into()) }],
            ..Default::default()
        };
        // Our own state and that of somebody who is no friend stay here.
        let friends = [friend, me, 76561198000000555].map(state).to_vec();
        receive(&mut st, net::emsg::CLIENT_PERSONA_STATE, &proto::CMsgClientPersonaState { friends, ..Default::default() }, &sink);
        let events = st.ipc.waiting(&game);
        let [GameEvent::FriendChanged(f)] = &events[..] else { panic!("{events:?}") };
        assert_eq!((f.steam_id, f.relationship, f.game, f.lobby), (friend, 3, 526870, 42));
        assert_eq!((f.server_ip, f.server_port, f.query_port), (0x0A00_0001, 7777, 15777));
        assert_eq!(f.rich, [("connect".to_string(), "+connect_lobby 42".to_string())]);
        // A game that starts now hears the same at once; another one no rich presence.
        assert_eq!(serde_json::to_string(&st.ipc_session(526870).friends).unwrap(), serde_json::to_string(&[f]).unwrap());
        assert!(st.ipc_session(480).friends[0].rich.is_empty());
    }

    #[tokio::test]
    async fn a_running_game_gets_the_join() {
        use crate::ipc::protocol::GameEvent;
        let (me, friend) = (76561198000000123, 76561198000000999);
        let mut st = session(&net::Connection::loopback().0, me, friend);
        let told = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let sink: crate::Sink = std::sync::Arc::new({
            let told = told.clone();
            move |e| told.lock().unwrap().push(format!("{e:?}"))
        });
        let (exit_tx, _exit_rx) = tokio::sync::mpsc::unbounded_channel();
        let p = st.personas.get_mut(&friend).unwrap();
        (p.game_app_id, p.lobby) = (Some(730), Some(42));
        st.apps.insert(730, model::OwnedApp { app_id: 730, name: "Game".into(), ..Default::default() });
        let play = |st: &mut super::Online, connect: &str| {
            st.launch(730, "/nowhere".as_ref(), &crate::LaunchArgs::join(friend, connect), &sink, &exit_tx).unwrap();
            std::mem::take(&mut *told.lock().unwrap())
        };
        // On the windowless host only the overlay has a token: nobody would hear it.
        let host = st.ipc.register_overlay(730);
        assert!(!st.join_running(730, friend, "+connect_lobby 42"));
        assert!(play(&mut st, "+connect_lobby 42")[0].contains("already running"));
        st.ipc.forget(&host);

        let game = st.ipc.register(730);
        assert!(play(&mut st, "")[0].contains("already running"), "a second Play is no join");
        assert_eq!(play(&mut st, "+connect_lobby 42"), ["LaunchCancelled { app_id: 730 }"], "nothing starts, so no window waits for it");
        // What a friend's game says of itself, also about a server.
        assert!(st.join_running(730, friend, "+connect 10.0.0.1:27015"));
        // The same place through somebody in a group chat: nobody is named.
        assert!(st.join_running(730, 7, "+connect 10.0.0.1:27015"));
        let events = st.ipc.waiting(&game);
        let joins: Vec<_> = events.iter().map(|e| if let GameEvent::JoinRequested { lobby, friend, connect } = e { (*lobby, *friend, connect.as_str()) } else { panic!("{e:?}") }).collect();
        assert_eq!(joins, [(42, friend, "+connect_lobby 42"), (0, friend, "+connect 10.0.0.1:27015"), (0, 0, "+connect 10.0.0.1:27015")]);
    }

    #[tokio::test]
    async fn a_running_game_gets_a_server_as_an_address() {
        use crate::ipc::protocol::GameEvent;
        let (me, friend) = (76561198000000123, 76561198000000999);
        let mut st = session(&net::Connection::loopback().0, me, friend);
        // They play there too, and are not named.
        st.personas.get_mut(&friend).unwrap().server = Some("10.0.0.1:27015".into());
        let game = st.ipc.register(730);
        let long = format!("+connect {}.example.com", "a".repeat(60));
        for connect in ["+connect 10.0.0.1:27015", "+connect 10.0.0.1:27015 +password pw", &long, "+connect_lobby 42"] {
            assert!(st.join_running(730, 0, connect));
        }
        let events = st.ipc.waiting(&game);
        let [GameEvent::ServerRequested { server: a, password: none }, GameEvent::ServerRequested { server: b, password }, GameEvent::JoinRequested { lobby: 0, friend: 0, connect }, GameEvent::JoinRequested { lobby: 42, friend: 0, .. }] = &events[..] else { panic!("{events:?}") };
        assert_eq!([a, none, b, password], ["10.0.0.1:27015", "", "10.0.0.1:27015", "pw"]);
        assert_eq!(*connect, long, "too long for the callback of a server");
    }

    #[test]
    fn a_shared_copy_is_free_until_the_family_plays_them_all() {
        use std::collections::HashMap;
        let (me, one, two, app) = (100, 200, 300, 420);
        let family = |owners: &[model::SteamId]| model::Family {
            shared: vec![model::SharedApp { app_id: app, name: "Game".into(), owners: owners.to_vec(), excluded: false }],
            ..Default::default()
        };
        let running = |players: &[model::SteamId]| HashMap::from([(app, players.to_vec())]);
        let in_use = |owners: &[_], players: &[_]| super::shared_copy_in_use(&family(owners), &running(players), app, me);
        assert_eq!(super::shared_copy_in_use(&model::Family::default(), &running(&[one]), app, me), None, "not a shared game");
        assert_eq!(super::shared_copy_in_use(&family(&[one]), &HashMap::new(), app, me), None, "nobody plays");
        assert_eq!(in_use(&[one], &[one]), Some(vec![one]));
        assert_eq!(in_use(&[one], &[two]), Some(vec![two]), "a borrowed copy is in use too");
        assert_eq!(in_use(&[one, two], &[one]), None, "the second copy is free");
        assert_eq!(in_use(&[one, two], &[me, one]), None, "one of them is what I play");
        assert_eq!(in_use(&[one, two], &[one, two]), Some(vec![one, two]));
        assert_eq!(in_use(&[one, me], &[one, two]), None, "I have a copy of my own");
    }

    #[tokio::test]
    async fn prices_follow_the_country_of_the_wallet() {
        use crate::game_page::Block;
        let (conn, mut sent) = net::Connection::loopback();
        let mut st = session(&conn, 76561198000000123, 76561198000000999);
        let (tx, mut countries) = tokio::sync::mpsc::unbounded_channel();
        let sink: crate::Sink = std::sync::Arc::new(move |e| {
            if let crate::Event::WalletCountry(c) = e {
                let _ = tx.send(c);
            }
        });
        let asks_again = |st: &super::Online| st.pages.due(440, Block::Dlc, std::time::Instant::now());
        assert!(asks_again(&st));

        // A dollar wallet that signs in from Turkey keeps the American store.
        let wallet = proto::CMsgClientWalletInfoUpdate { has_wallet: Some(true), currency: Some(1), ..Default::default() };
        receive(&mut st, net::emsg::CLIENT_WALLET_INFO_UPDATE, &wallet, &sink);
        assert!(asks_again(&st));
        let from = |ip: &str| proto::CMsgClientAccountInfo { ip_country: Some(ip.into()), ..Default::default() };
        receive(&mut st, net::emsg::CLIENT_ACCOUNT_INFO, &from("TR"), &sink);
        assert_eq!((st.cart_country().as_deref(), asks_again(&st)), (Some("US"), false));

        // Steam names the wallet's country.
        let answer = |country: &str| proto::webui::CUserAccountGetWalletDetailsResponse { has_wallet: Some(true), user_country_code: Some("TR".into()), wallet_country_code: Some(country.into()), ..Default::default() };
        let mut reply = |code: i32, country: &str| {
            let mut asked = std::iter::from_fn(|| net::Packet::decode(&sent.try_recv().ok()?).unwrap());
            let p = asked.find(|p| p.header.target_job_name() == "UserAccount.GetClientWalletDetails#1").expect("not asked");
            let header = proto::CMsgProtoBufHeader { jobid_target: p.header.jobid_source, eresult: Some(code), ..Default::default() };
            conn.receive(net::Packet { header, body: proto::Message::encode_to_vec(&answer(country)), ..p });
        };
        tokio::task::yield_now().await;
        reply(1, "AR");
        assert_eq!(countries.recv().await.as_deref(), Some("AR"));
        assert_eq!((st.cart_country().as_deref(), asks_again(&st)), (Some("AR"), true));
        // From then on the connection doesn't matter.
        receive(&mut st, net::emsg::CLIENT_ACCOUNT_INFO, &from("US"), &sink);
        assert_eq!((st.cart_country().as_deref(), asks_again(&st)), (Some("AR"), false));

        // The next news of the wallet asks again; an error or the same country changes nothing.
        for (code, country) in [(2, "US"), (1, "AR"), (1, ""), (1, "a country")] {
            receive(&mut st, net::emsg::CLIENT_WALLET_INFO_UPDATE, &wallet, &sink);
            tokio::task::yield_now().await;
            reply(code, country);
            tokio::task::yield_now().await;
            tokio::task::yield_now().await;
            assert_eq!((st.cart_country().as_deref(), asks_again(&st)), (Some("AR"), false), "{code} {country}");
        }
        assert!(countries.try_recv().is_err());
    }

    #[tokio::test]
    async fn what_a_payment_changes_is_asked_for_without_an_error_to_show() {
        let (conn, mut sent) = net::Connection::loopback();
        let st = session(&conn, 76561198000000123, 76561198000000999);
        let (tx, mut events) = tokio::sync::mpsc::unbounded_channel();
        let sink: crate::Sink = std::sync::Arc::new(move |e| _ = tx.send(e));
        st.load_paid(&sink);
        for _ in 0..3 {
            let p = net::Packet::decode(&sent.recv().await.expect("not asked")).unwrap().unwrap();
            let asked = p.header.target_job_name().to_owned();
            // Steam refuses the cart, and has a wishlist.
            let refused = asked == "AccountCart.GetCart#1";
            assert!(refused || ["UserAccount.GetClientWalletDetails#1", "Wishlist.GetWishlist#1"].contains(&asked.as_str()), "{asked}");
            let header = proto::CMsgProtoBufHeader { jobid_target: p.header.jobid_source, eresult: Some(if refused { 2 } else { 1 }), ..Default::default() };
            conn.receive(net::Packet { header, body: Vec::new(), ..p });
        }
        drop((st, sink));
        let only = events.recv().await;
        assert!(matches!(only, Some(crate::Event::Wishlist(_))), "{only:?}");
        assert!(events.recv().await.is_none());
    }

    #[tokio::test]
    async fn what_a_web_page_may_have_changed_is_asked_for() {
        let (conn, mut sent) = net::Connection::loopback();
        let mut st = session(&conn, 76561198000000123, 76561198000000999);
        let (tx, mut events) = tokio::sync::mpsc::unbounded_channel();
        let sink: crate::Sink = std::sync::Arc::new(move |e| _ = tx.send(e));
        st.link = crate::Link::Offline;
        st.load_after_web(vec![76561198000000123], "french".into(), &sink);
        st.link = crate::Link::Online;
        assert!(sent.try_recv().is_err() && events.try_recv().is_err(), "nobody would answer");
        // The store alone says nothing about a profile.
        st.load_after_web(vec![], "french".into(), &sink);
        assert!(matches!(events.try_recv(), Ok(crate::Event::WebPageLeft { profiles }) if profiles.is_empty()));
        let mut asked = std::collections::BTreeSet::new();
        let mut until = async |jobs: &[&str]| {
            while !jobs.iter().all(|job| asked.contains(*job)) {
                let p = net::Packet::decode(&sent.recv().await.expect("not asked")).unwrap().unwrap();
                asked.insert(p.header.target_job_name().to_owned());
            }
            asked.clone()
        };
        let paid = until(&["AccountCart.GetCart#1", "UserAccount.GetClientWalletDetails#1", "Wishlist.GetWishlist#1"]).await;
        assert!(!paid.contains("Player.GetProfileItemsEquipped#1"));
        st.load_after_web(vec![76561198000000123], "french".into(), &sink);
        until(&["Player.GetProfileItemsEquipped#1"]).await;
    }

    #[tokio::test]
    async fn the_wallet_can_be_asked_for() {
        use proto::webui::CUserAccountGetWalletDetailsResponse as Details;
        let (conn, mut sent) = net::Connection::loopback();
        let st = session(&conn, 76561198000000123, 76561198000000999);
        let (tx, mut wallets) = tokio::sync::mpsc::unbounded_channel();
        let sink: crate::Sink = std::sync::Arc::new(move |e| {
            if let crate::Event::Wallet { balance, currency, pending } = e {
                let _ = tx.send((balance, currency, pending));
            }
        });
        let full = Details { has_wallet: Some(true), balance: Some(1500), delayed_balance: Some(20), currency_code: Some(3), ..Default::default() };
        // No wallet, or an answer without its balance, leaves the one that is known.
        for (answer, news) in [(full.clone(), Some((1500, 3, 20))), (Details { has_wallet: Some(false), ..full.clone() }, None), (Details { balance: None, ..full }, None)] {
            st.load_wallet(&sink);
            tokio::task::yield_now().await;
            let p = net::Packet::decode(&sent.try_recv().expect("not asked")).unwrap().unwrap();
            assert_eq!(p.header.target_job_name(), "UserAccount.GetClientWalletDetails#1");
            let header = proto::CMsgProtoBufHeader { jobid_target: p.header.jobid_source, eresult: Some(1), ..Default::default() };
            conn.receive(net::Packet { header, body: proto::Message::encode_to_vec(&answer), ..p });
            tokio::task::yield_now().await;
            tokio::task::yield_now().await;
            assert_eq!(wallets.try_recv().ok(), news);
        }
    }

    #[tokio::test]
    async fn refused_notification_choices_come_back() {
        let (conn, mut sent) = net::Connection::loopback();
        let mut st = session(&conn, 76561198000000123, 76561198000000999);
        let (tx, mut events) = tokio::sync::mpsc::unbounded_channel();
        let sink: crate::Sink = std::sync::Arc::new(move |e| _ = tx.send(e));
        let prefs = |targets| model::NotifyPrefs(vec![(2, targets)]);
        let entry = |targets| vec![proto::webui::SteamNotificationPreference { notification_type: Some(2), notification_targets: Some(targets) }];
        let mut reply = |method: &str, code: i32, body: Vec<u8>| {
            let mut asked = std::iter::from_fn(|| net::Packet::decode(&sent.try_recv().ok()?).unwrap());
            let p = asked.find(|p| p.header.target_job_name() == method).unwrap_or_else(|| panic!("{method} not asked"));
            let header = proto::CMsgProtoBufHeader { jobid_target: p.header.jobid_source, eresult: Some(code), ..Default::default() };
            let asked = p.body.clone();
            conn.receive(net::Packet { header, body, ..p });
            asked
        };

        st.load_notify_prefs(Some(prefs(9)), &sink);
        assert!(matches!(events.recv().await, Some(crate::Event::NotifyPrefs(Some(p))) if p == prefs(9)), "shown at once");
        tokio::task::yield_now().await;
        let asked = reply("SteamNotification.SetPreferences#1", 2, vec![]);
        assert_eq!(asked, proto::Message::encode_to_vec(&proto::webui::CSteamNotificationSetPreferencesRequest { preferences: entry(9) }));
        assert!(matches!(events.recv().await, Some(crate::Event::StoreError(_))));
        tokio::task::yield_now().await;
        reply("SteamNotification.GetPreferences#1", 1, proto::Message::encode_to_vec(&proto::webui::CSteamNotificationGetPreferencesResponse { preferences: entry(1) }));
        assert!(matches!(events.recv().await, Some(crate::Event::NotifyPrefs(Some(p))) if p == prefs(1)));

        // The official client changed them.
        let header = proto::CMsgProtoBufHeader { target_job_name: Some("SteamNotificationClient.PreferencesUpdated#1".into()), ..Default::default() };
        let raw = net::Packet::encode(net::emsg::SERVICE_METHOD, &header, &proto::webui::CSteamNotificationPreferencesUpdatedNotification { preferences: entry(3) });
        st.handle(net::Packet::decode(&raw).unwrap().unwrap(), &sink, &tokio::sync::mpsc::unbounded_channel().0).unwrap();
        assert!(matches!(events.recv().await, Some(crate::Event::NotifyPrefs(Some(p))) if p == prefs(3)));
    }

    #[tokio::test]
    async fn another_sign_in_country_asks_for_the_prices_again() {
        use crate::game_page::Block;
        let (conn, _sent) = net::Connection::loopback();
        let mut st = session(&conn, 76561198000000123, 76561198000000999);
        let sink: crate::Sink = std::sync::Arc::new(|_| {});
        st.country = "NL".into();
        st.wallet_currency = Some(3);
        st.load_game_page(440, "english".into(), &sink);
        // The same network again, one in France, one in a country with other prices.
        for (ip, cart, again) in [("NL", "NL", false), ("FR", "FR", true), ("CH", "DE", true), ("US", "DE", false)] {
            let info = proto::CMsgClientAccountInfo { ip_country: Some(ip.into()), ..Default::default() };
            receive(&mut st, net::emsg::CLIENT_ACCOUNT_INFO, &info, &sink);
            assert_eq!(st.cart_country().as_deref(), Some(cart));
            assert_eq!(st.pages.due(440, Block::Dlc, std::time::Instant::now()), again, "{ip}");
        }
    }

    #[tokio::test]
    async fn a_new_connection_leaves_its_own_number_out_of_the_computers() {
        use proto::webui::{CClientCommGetAllClientLogonInfoResponse as Computers, CClientCommGetAllClientLogonInfoResponseSession as Session};
        let me = 76561198000000129;
        let (old, mut old_sent) = net::Connection::loopback();
        let mut st = session(&old, me, 76561198000000999);
        let (events_tx, mut events) = tokio::sync::mpsc::unbounded_channel();
        let sink: crate::Sink = std::sync::Arc::new(move |e| _ = events_tx.send(e));
        let mut computers = async |st: &super::Online, sent: &mut tokio::sync::mpsc::UnboundedReceiver<Vec<u8>>| {
            st.remote_pcs.look(&st.conn, &sink);
            loop {
                let mut p = net::Packet::decode(&sent.recv().await.unwrap()).unwrap().unwrap();
                if p.header.target_job_name() == "ClientComm.GetAllClientLogonInfo#1" {
                    let sessions = [7, 9].map(|id| Session { client_instanceid: Some(id), machine_name: Some(format!("pc {id}")), device_type: Some(1), ..Default::default() }).into();
                    p.header = proto::CMsgProtoBufHeader { jobid_target: p.header.jobid_source, eresult: Some(1), ..Default::default() };
                    st.conn.receive(net::Packet { body: proto::Message::encode_to_vec(&Computers { sessions, refetch_interval_sec: None }), ..p });
                    break;
                }
            }
            loop {
                if let crate::Event::RemotePcs(pcs) = events.recv().await.unwrap() {
                    return pcs;
                }
            }
        };
        let ids = |pcs: &[crate::client_comm::Pc]| pcs.iter().map(|p| p.id).collect::<Vec<_>>();
        assert_eq!(ids(&computers(&st, &mut old_sent).await), [7, 9], "Steam gave this session no number");
        let (conn, mut sent) = net::Connection::loopback();
        st.reconnected(conn, super::Logon { steam_id: me, heartbeat: 60, cell_id: 0, public_ip: 0, instance: 9, flags: 0, parental: None, time: 0 }, &(std::sync::Arc::new(|_| {}) as crate::Sink));
        let pcs = computers(&st, &mut sent).await;
        assert_eq!(ids(&pcs), [7]);

        // Another account has other computers.
        let mut state = crate::State::default();
        for (event, left) in [(crate::Event::LoggedIn { steam_id: me, account: "a".into() }, 0), (crate::Event::RemotePcs(pcs), 1), (crate::Event::LoggedIn { steam_id: me, account: "a".into() }, 1), (crate::Event::LoggedIn { steam_id: 5, account: "b".into() }, 0)] {
            state.apply(&event);
            assert_eq!(state.remote_pcs.len(), left);
        }

        // The connection drops: they stay listed, and what they do is not known until Steam says so again.
        let known = |state: &crate::State| state.remote_pcs.iter().map(|p| p.apps.is_some()).collect::<Vec<_>>();
        let attic = crate::client_comm::Pc { id: 7, apps: Some(Default::default()), ..Default::default() };
        for (event, games) in [(crate::Event::RemotePcs(vec![attic.clone()]), true), (crate::Event::Link(crate::Link::Reconnecting { attempt: 1, retry_in: 0 }), false), (crate::Event::RemotePcs(vec![attic.clone()]), false), (crate::Event::Link(crate::Link::Online), false), (crate::Event::RemotePcs(vec![attic]), true)] {
            state.apply(&event);
            assert_eq!(known(&state), [games]);
        }
    }

    #[tokio::test]
    async fn presence_resync_and_playing_session_state_unblock() {
        let me: model::SteamId = 76561198000000123;
        let friend: model::SteamId = 76561198000000999;
        let (conn, mut rx) = net::Connection::loopback();
        conn.set_session(me, 77);
        let mut st = session(&conn, me, friend);

        // While blocked by another playing session, nothing is sent.
        st.sync_playing_presence();
        assert!(rx.try_recv().is_err());

        // When Steam reports playing_blocked=false, Aurora re-sends GamesPlayed + RichPresence.
        let (apps_tx, _apps_rx) = tokio::sync::mpsc::unbounded_channel();
        let sink: crate::Sink = std::sync::Arc::new(|_| {});
        let raw_unblock = net::Packet::encode(
            net::emsg::CLIENT_PLAYING_SESSION_STATE,
            &proto::CMsgProtoBufHeader::default(),
            &proto::CMsgClientPlayingSessionState { playing_blocked: Some(false), playing_app: Some(0) },
        );
        let pkt = net::Packet::decode(&raw_unblock).unwrap().unwrap();
        assert!(st.handle(pkt, &sink, &apps_tx).unwrap().is_none());
        assert!(!st.playing_blocked);

        let p1 = net::Packet::decode(&rx.try_recv().expect("games_played packet")).unwrap().unwrap();
        assert_eq!(p1.emsg, net::emsg::CLIENT_GAMES_PLAYED_WITH_DATA_BLOB);
        let gp: proto::CMsgClientGamesPlayed = p1.body().unwrap();
        assert_eq!(gp.games_played.len(), 1);
        assert_eq!(gp.games_played[0].game_id, Some(730));
        assert_eq!(gp.games_played[0].process_id, Some(1234));
        assert_eq!(gp.games_played[0].owner_id, Some(model::account_id(me)));

        let p2 = net::Packet::decode(&rx.try_recv().expect("rich_presence packet")).unwrap().unwrap();
        assert_eq!(p2.emsg, 7501);
        assert_eq!(p2.header.routing_appid, Some(730));
        let rp: proto::CMsgClientRichPresenceUpload = p2.body().unwrap();
        assert_eq!(rp.steamid_broadcast, vec![friend]);
        let parsed = vdf::binary::parse(rp.rich_presence_kv()).unwrap();
        assert_eq!(parsed.obj("RP").and_then(|o| o.str("steam_display")), Some("#Status_Playing"));

        // Multi-game tracking: removing one game keeps the other active.
        let playing = |st: &super::Online, app| st.playing.iter().any(|&(id, _)| id == app);
        st.add_playing(440, 5678);
        assert!(playing(&st, 730));
        assert!(playing(&st, 440));
        assert!(st.remove_playing(440));
        assert!(playing(&st, 730));
        assert!(!playing(&st, 440));
    }
}

/// The achievements you have, by key, and when you got them. Steam's own
/// interface takes AccessDenied and AccountNotFound (18) as "none". Any other
/// error, such as a busy server, doesn't say what you have.
fn unlock_times(answer: net::Result<CPlayerGetUserAchievementsResponse>) -> net::Result<HashMap<u32, u64>> {
    match answer {
        Ok(m) => Ok(m.achievements.iter().filter(|a| a.unlocked()).map(|a| (a.internal_key(), a.unlock_time() as u64)).collect()),
        Err(net::Error::EResult(eresult::ACCESS_DENIED | 18, _)) => Ok(HashMap::new()),
        Err(e) => Err(e),
    }
}

#[cfg(test)]
mod achievement_tests {
    use super::*;
    use proto::c_player_get_user_achievements_response::Achievement;

    #[test]
    fn a_busy_steam_does_not_lock_achievements() {
        let have = |key, unlocked, time| Achievement { internal_key: Some(key), unlocked: Some(unlocked), unlock_time: Some(time), ..Default::default() };
        let answer = CPlayerGetUserAchievementsResponse { achievements: vec![have(1, true, 50), have(2, false, 0)], ..Default::default() };
        assert_eq!(unlock_times(Ok(answer)).unwrap(), HashMap::from([(1, 50)]));
        // Fail, NoConnection, Busy, Timeout, ServiceUnavailable, TryAnotherCM, RateLimitExceeded.
        for code in [2, 3, 10, 16, 20, 48, 84] {
            assert!(unlock_times(Err(net::Error::EResult(code, String::new()))).is_err(), "{code}");
        }
        assert!(unlock_times(Err(net::Error::Timeout)).is_err());
        assert!(unlock_times(Err(net::Error::EResult(15, String::new()))).unwrap().is_empty());
    }
}

/// The wishlist in its own order ("Your rank"), as (game, date added).
fn wishlist_in_order(items: &[proto::webui::CWishlistGetWishlistResponseWishlistItem]) -> Vec<(AppId, u64)> {
    let mut ranked: Vec<crate::wishlist::Ranked> =
        items.iter().map(|i| crate::wishlist::Ranked { app_id: i.appid(), priority: i.priority(), added: i.date_added() as u64 }).collect();
    crate::wishlist::sort(&mut ranked);
    ranked.into_iter().map(|r| (r.app_id, r.added)).collect()
}

/// Somebody's wishlist as Steam shows it. A hidden one comes empty, so a refusal counts as that too.
fn wishlist_shown(answer: net::Result<proto::webui::CWishlistGetWishlistResponse>) -> Result<Vec<(AppId, u64)>, String> {
    match answer {
        Ok(r) => Ok(wishlist_in_order(&r.items)),
        Err(net::Error::EResult(eresult::ACCESS_DENIED, _)) => Ok(Vec::new()),
        Err(e) => Err(e.to_string()),
    }
}

#[cfg(test)]
#[test]
fn a_wishlist_that_is_hidden_is_an_empty_one() {
    use proto::webui::*;
    let item = |appid, priority, date_added| CWishlistGetWishlistResponseWishlistItem { appid: Some(appid), priority: Some(priority), date_added: Some(date_added) };
    // By rank. Games without one stand at the end.
    let answer = CWishlistGetWishlistResponse { items: vec![item(10, 0, 5), item(20, 2, 6), item(30, 1, 7)] };
    assert_eq!(wishlist_shown(Ok(answer)), Ok(vec![(30, 7), (20, 6), (10, 5)]));
    assert_eq!(wishlist_shown(Ok(Default::default())), Ok(vec![]));
    assert_eq!(wishlist_shown(Err(net::Error::EResult(eresult::ACCESS_DENIED, String::new()))), Ok(vec![]));
    assert!(wishlist_shown(Err(net::Error::Timeout)).is_err());
}

/// The games of an account, or why Steam does not tell them ("private").
async fn owned_games(conn: &Connection, req: &CPlayerGetOwnedGamesRequest) -> Result<Vec<c_player_get_owned_games_response::Game>, String> {
    match conn.call::<_, CPlayerGetOwnedGamesResponse>("Player.GetOwnedGames#1", req).await {
        // Steam answers a private profile with an empty reply.
        Ok(r) if r.game_count.is_none() && r.games.is_empty() => Err("private".to_string()),
        Ok(r) => Ok(r.games),
        Err(net::Error::EResult(code, _)) if code == eresult::ACCESS_DENIED => Err("private".to_string()),
        Err(e) => Err(e.to_string()),
    }
}

/// Fetch the signed-in user's Steam Points balance via `ILoyaltyRewardsService/GetSummary/v1/`.
async fn fetch_points_balance(conn: &net::Connection, refresh_token: &str, me: SteamId) -> Result<u64, String> {
    if refresh_token.is_empty() || me == 0 {
        return Err("Not signed in".into());
    }
    let token_req = proto::CAuthenticationAccessTokenGenerateForAppRequest {
        refresh_token: Some(refresh_token.to_string()),
        steamid: Some(me),
        ..Default::default()
    };
    let tok: proto::CAuthenticationAccessTokenGenerateForAppResponse = conn
        .call("Authentication.GenerateAccessTokenForApp#1", &token_req)
        .await
        .map_err(|e| e.to_string())?;
    let access = tok.access_token();
    if access.is_empty() {
        return Err("No access token".into());
    }
    let v: serde_json::Value = crate::http()
        .get("https://api.steampowered.com/ILoyaltyRewardsService/GetSummary/v1/")
        .timeout(std::time::Duration::from_secs(12))
        .query(&[("access_token", access), ("steamid", &me.to_string())])
        .send()
        .await
        .map_err(|e| e.to_string())?
        .error_for_status()
        .map_err(|e| e.to_string())?
        .json()
        .await
        .map_err(|e| e.to_string())?;
    let pts = v
        .get("response")
        .and_then(|r| r.get("summary"))
        .and_then(|s| s.get("points"))
        .and_then(|p| p.as_u64().or_else(|| p.as_str().and_then(|s| s.parse().ok())))
        .ok_or_else(|| "Steam didn't return a points balance".to_string())?;
    Ok(pts)
}
