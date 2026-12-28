//! Games whose saves Steam asks about when you press Play.

use client::Event;
use model::{AppId, CloudElsewhere, CloudReport, CloudSession};

/// Another computer isn't done with its saves.
pub const WITCHER_3: AppId = 292030;
/// Its saves can't be synced.
const PORTAL: AppId = 400;

pub fn asks(app_id: AppId) -> bool {
    matches!(app_id, WITCHER_3 | PORTAL)
}

/// The answer to Play.
pub fn play(app_id: AppId, args: client::LaunchArgs, now: u64) -> Option<Event> {
    if args.cloud_anyway {
        return None;
    }
    let mut report = CloudReport { app_id, finished: now, ..Default::default() };
    if app_id == WITCHER_3 {
        report.elsewhere = vec![CloudElsewhere { machine: "steamdeck".into(), state: CloudSession::NotUploaded, time: now - 3 * 3600, device: 544, here: false }];
    } else {
        report.errors = vec![(String::new(), "Couldn't reach Steam Cloud: Steam is temporarily unavailable".into())];
    }
    Some(Event::CloudReport { report, held_launch: Some(args) })
}
