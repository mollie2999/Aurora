//! What Steam Cloud is told around a game, so that another computer of the
//! account knows whether the newest save is in the cloud yet.
//!
//! The order is the one of Steam's own client (`CClientJobRemoteStorageSync`
//! in steamclient, `CCloudManager` in steamui, public beta of 24 December
//! 2026). The messages are in `steammessages_cloud.steamclient.proto`.
//!
//! | When | Call | What an answer means |
//! |---|---|---|
//! | Play, connected | 1. `GetAppFileChangelist` | None: Steam is told nothing, nothing is fetched, the player is asked ("Unable to Sync"). |
//! | | 2. `SignalAppLaunchIntent` | `TooManyPending`: another computer still plays or has saves to send. Nothing is fetched, the player is asked ("Cloud Out of Date"). "Play anyway" goes back to 1 with `ignore_pending_operations`. Any other error is logged and passed over. |
//! | | 3. `ClientFileDownload`, one per newer save | A conflict or a failure: the player is asked, and Steam hears 7 at once. |
//! | | 4. the game starts | It doesn't after all: 5 to 7 follow now. |
//! | Cancel before the game runs | 7, once the call of the moment is through | |
//! | Play without a sync, after such a question | 2 with `ignore_pending_operations`, then 4 | Not waited for. |
//! | The game closed, or crashed | 5. `GetAppFileChangelist` | None: Steam is told nothing. 5 to 7 are for the next connection. |
//! | | 6. `BeginAppUploadBatch`, the files, `CompleteAppUploadBatchBlocking` | Only saves that nobody else changed since the last sync. |
//! | | 7. `SignalAppExitSyncDone` | `uploads_required`: there was something to send. `uploads_completed`: nothing of it is left here. A save that couldn't be fetched is neither. |
//! | | 8. a batch without saves of the player | Only for the names that older versions of Aurora gave, see [`cloud::tidy`]. |
//! | Play, not connected | 4 only | 5 to 7 are for the next connection. |
//! | Aurora ended before the game | nothing | 5 to 7 at the next sign-in, once the game has closed. |
//!
//! Who does this depends on the way a game starts. In the official client all
//! of it is Steam's own work, its questions included, and Aurora says nothing.
//! On the windowless host nobody else does it: the engine has the job for
//! these steps, but only steamui, which the host doesn't load, asks for it.
//!
//! One thing differs from Steam. When the player is asked about a conflict or
//! a failure, Steam keeps the session open until the answer. Here it is closed
//! with 7 and opened again by the answer, so a question that nobody answers
//! doesn't look like a running game to the other computers.

use crate::cloud::{self, Keep, Mode, Target};
use crate::offline;
use model::{AppId, CloudElsewhere, CloudReport, CloudSession};
use net::Connection;
use proto::*;
use std::hash::{BuildHasher, Hasher};
use std::sync::atomic::{AtomicBool, Ordering};

/// Steam's number for a PC (`EGamingDeviceType`).
const DEVICE_PC: i32 = 1;

/// The number by which Steam Cloud knows this copy of Aurora. It stays the
/// same between starts. Steam's own client has one too, a different one: the
/// two keep separate records of what they have sent.
pub(crate) fn client_id() -> u64 {
    static ID: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    *ID.get_or_init(|| {
        let path = crate::store::config_dir().join("cloud").join("client-id");
        if let Some(id) = std::fs::read_to_string(&path).ok().and_then(|s| s.trim().parse().ok()).filter(|id| *id != 0) {
            return id;
        }
        // Keyed by the system's random numbers.
        let id = std::hash::RandomState::new().build_hasher().finish().max(1);
        if let Err(e) = crate::store::write_private(&path, id.to_string().as_bytes()) {
            tracing::warn!("couldn't save the Steam Cloud id of this computer: {e}");
        }
        id
    })
}

/// The name of this computer, which the question on another one shows.
pub fn machine_name() -> String {
    ["COMPUTERNAME", "HOSTNAME"]
        .iter()
        .find_map(|name| std::env::var(name).ok())
        .or_else(|| std::fs::read_to_string("/proc/sys/kernel/hostname").ok())
        .map(|name| name.trim().to_string())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "Aurora".into())
}

/// Steps 1 to 3 for a game that is about to start. With `mode`
/// [`Mode::Sync`], after a conflict, the saves the player kept also go up.
/// The second value says whether the game may start. Otherwise the player has
/// to be asked first, unless `stop` was set on the way.
pub(crate) async fn before(conn: &Connection, t: &Target, mode: Mode, keep: Option<Keep>, play_anyway: bool, stop: &AtomicBool) -> (CloudReport, bool) {
    let mut report = cloud::report(t);
    let Some(list) = cloud::list(conn, t, &mut report).await else { return (report, false) };
    if stop.load(Ordering::Relaxed) {
        return (report, false);
    }
    let (go, elsewhere) = launch_intent(conn, t.app_id, play_anyway).await;
    report.asked = elsewhere.is_some();
    report.elsewhere = elsewhere.unwrap_or_default();
    if !go {
        return (report, false);
    }
    offline::add_cloud_open(t.steam_id, t.app_id, &t.install_dir);
    cloud::apply(conn, t, mode, keep, &list, stop, &mut report).await;
    let start = settled(&report) && !stop.load(Ordering::Relaxed);
    if !start {
        exit_sync_done(conn, &report);
        // Steam was told of saves that wait here, so they are sent later even if the game isn't started again.
        if report.waiting > 0 {
            offline::add_cloud_pending(t.steam_id, t.app_id, &t.install_dir);
        }
        offline::remove_cloud_open(t.steam_id, t.app_id);
    }
    (report, start)
}

/// Steps 5 to 7, for a game that has closed or when the player asks for a sync.
pub(crate) async fn after(conn: &Connection, t: &Target, mode: Mode, keep: Option<Keep>) -> CloudReport {
    let mut report = cloud::report(t);
    if let Some(list) = cloud::list(conn, t, &mut report).await {
        let mut dropped = cloud::apply(conn, t, mode, keep, &list, &AtomicBool::new(false), &mut report).await;
        exit_sync_done(conn, &report);
        // The saves are through, so no start of the game waits for this, here or elsewhere.
        if mode != Mode::Check && settled(&report) && cloud::untidy(&list) {
            dropped += cloud::tidy(conn, t, &mut report).await;
        }
        // There is room now for a save that Steam refused. Each turn takes files away, so this ends.
        if dropped > 0 && !report.left_out.is_empty() {
            let next = Box::pin(after(conn, t, mode, None)).await;
            return CloudReport { uploaded: next.uploaded + report.uploaded, downloaded: next.downloaded + report.downloaded, ..next };
        }
        cloud::usage(conn, t, &mut report).await;
    }
    report
}

/// The game starts without steps 1 and 3. The other computers should still
/// hear that it runs here.
pub(crate) async fn unsynced(conn: &Connection, app_id: AppId) {
    launch_intent(conn, app_id, true).await;
}

/// The official client starts the game after all, and settles its saves.
pub(crate) fn hand_over(conn: &Connection, app_id: AppId) {
    exit_sync_done(conn, &CloudReport { app_id, ..Default::default() });
}

/// There is nothing to try again or to ask: what is still missing in the
/// cloud found no room there.
pub(crate) fn settled(report: &CloudReport) -> bool {
    report.errors.is_empty() && report.conflicts.is_empty()
}

/// Tell Steam that the game is about to start. Returns whether it may, and
/// the other computers that Steam Cloud still waits for, if it told.
async fn launch_intent(conn: &Connection, app_id: AppId, play_anyway: bool) -> (bool, Option<Vec<CloudElsewhere>>) {
    let ask = async |ignore: bool| -> net::Result<(bool, Vec<CCloudPendingRemoteOperation>)> {
        let request = CCloudAppLaunchIntentRequest {
            appid: Some(app_id),
            client_id: Some(client_id()),
            machine_name: Some(machine_name()),
            ignore_pending_operations: ignore.then_some(true),
            // As in the logon.
            os_type: Some(crate::session::OS_TYPE_WIN11 as i32),
            device_type: Some(DEVICE_PC),
        };
        let reply = conn.call_packet("Cloud.SignalAppLaunchIntent#1", &request).await?;
        let refused = reply.header.eresult() == net::eresult::TOO_MANY_PENDING;
        if !refused && reply.header.eresult() != net::eresult::OK {
            tracing::warn!("Steam Cloud didn't note the start of {app_id}: {}", net::eresult::describe(reply.header.eresult(), ""));
        }
        Ok((!refused, reply.body::<CCloudAppLaunchIntentResponse>().unwrap_or_default().pending_remote_operations))
    };
    // Steam's own client on this computer has saved to the same folders, so what it hasn't sent is here already.
    let ours = |o: &CCloudPendingRemoteOperation| {
        use ECloudPendingRemoteOperation::*;
        let over = matches!(o.operation(), KECloudPendingRemoteOperationNone | KECloudPendingRemoteOperationUploadPending);
        o.client_id() == client_id() || over && on_this_computer(o)
    };
    let answer = match ask(play_anyway).await {
        // What this computer left behind itself is no reason to ask.
        Ok((false, pending)) if !play_anyway && !pending.is_empty() && pending.iter().all(ours) => ask(true).await,
        answer => answer,
    };
    match answer {
        Ok((go, pending)) => (go, Some(pending.iter().filter(|o| !ours(o)).map(elsewhere).collect())),
        Err(e) => {
            tracing::warn!("couldn't tell Steam Cloud that {app_id} starts: {e}");
            (true, None)
        }
    }
}

/// Whether an operation is of this computer, by another client than Aurora.
// shortcut: two PCs with the same name aren't told apart; compare Steam's own client id once Aurora can read it.
fn on_this_computer(o: &CCloudPendingRemoteOperation) -> bool {
    o.device_type() == DEVICE_PC && o.machine_name().eq_ignore_ascii_case(&machine_name())
}

fn elsewhere(o: &CCloudPendingRemoteOperation) -> CloudElsewhere {
    use ECloudPendingRemoteOperation::*;
    CloudElsewhere {
        machine: o.machine_name().to_string(),
        state: match o.operation() {
            KECloudPendingRemoteOperationNone => CloudSession::Unknown,
            KECloudPendingRemoteOperationAppSessionActive => CloudSession::Running,
            KECloudPendingRemoteOperationUploadInProgress => CloudSession::Uploading,
            KECloudPendingRemoteOperationUploadPending => CloudSession::NotUploaded,
            KECloudPendingRemoteOperationAppSessionSuspended => CloudSession::Suspended,
        },
        time: o.time_last_updated().into(),
        device: o.device_type(),
        here: on_this_computer(o),
    }
}

/// Tell Steam that this computer is done with the saves of a game for now.
fn exit_sync_done(conn: &Connection, report: &CloudReport) {
    let done = CCloudAppExitSyncDoneNotification {
        appid: Some(report.app_id),
        client_id: Some(client_id()),
        uploads_completed: Some(report.waiting == 0),
        uploads_required: Some(report.uploaded + report.waiting > 0),
    };
    if let Err(e) = conn.notify_service("Cloud.SignalAppExitSyncDone#1", &done) {
        tracing::warn!("couldn't tell Steam Cloud that the saves of {} are done: {e}", report.app_id);
    }
}

#[cfg(all(test, target_os = "linux"))] // its game is a shell script
#[path = "cloud_game_tests.rs"]
pub(crate) mod tests;
