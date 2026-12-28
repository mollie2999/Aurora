//! What Steam recorded of your games, and the clips that you make of it here.
//!
//! Steam's folder is only read. Steam lists the clips that it made itself, so
//! those of Aurora go to a folder of Aurora and have the same form there. What
//! is Steam's is deleted only while nothing of Steam runs: it keeps a list of
//! its recordings and may be writing the next one.

use local::recordings::{self as disk, Recording};
use model::{AppId, SteamId};
use std::path::{Path, PathBuf};

/// What to ask for, as [`crate::Command::Recordings`]. The answer is an
/// [`crate::Event::Recordings`].
#[derive(Debug, Clone)]
pub enum Request {
    List { steam_root: PathBuf },
    /// Keep what lies between two times of `from`, in milliseconds.
    Save { from: Box<Recording>, start: u64, end: u64, name: String },
    /// It can't be undone. `own` for a clip in Aurora's folder.
    Delete { steam_root: PathBuf, recording: Box<Recording>, own: bool },
    /// Keep a picture out of a recording as a screenshot: three bytes for each point.
    Picture { steam_root: PathBuf, game: AppId, size: (u32, u32), rgb: Vec<u8> },
}

#[derive(Debug, Clone)]
pub enum Response {
    /// The newest first: those in Steam's folder and those in Aurora's.
    List { steam: Vec<Recording>, own: Vec<Recording> },
    /// The folder of the new clip.
    Saved(Result<PathBuf, String>),
    Deleted { key: String, result: Result<(), String> },
    /// The new screenshot.
    Picture(Result<PathBuf, String>),
}

/// Shown when Steam's files are to be deleted while it runs.
pub const STEAM_RUNS: &str = "Close Steam first. It keeps a list of its recordings while it runs.";

/// The clips are large, so they lie with the data and not with the settings.
fn own_folder() -> PathBuf {
    #[cfg(test)]
    let dir: Option<PathBuf> = None;
    #[cfg(not(test))]
    let dir = directories::ProjectDirs::from("dev", "SteamInRust", "SteamInRust").map(|d| d.data_dir().to_path_buf());
    dir.unwrap_or_else(crate::store::config_dir).join("recordings")
}

/// Do what was asked in these two folders. `closed` tells whether nothing of
/// Steam runs, at the moment of deleting. `account` owns the new screenshots.
pub fn answer(request: Request, account: u32, steam: impl Fn(&Path) -> PathBuf, own: &Path, closed: impl Fn() -> bool) -> Response {
    match request {
        Request::Picture { steam_root, game, size, rgb } => Response::Picture(crate::ingame::save_screenshot_rgb(&steam_root, account, game, size.0, size.1, rgb)),
        Request::List { steam_root } => {
            let known = !steam_root.as_os_str().is_empty();
            Response::List { steam: if known { disk::list(&steam(&steam_root)) } else { Vec::new() }, own: disk::list(own) }
        }
        Request::Save { from, start, end, name } => {
            let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
            Response::Saved(disk::save_clip(&from, start, end, own, &name, now).inspect_err(|e| tracing::warn!("a clip wasn't saved: {e}")))
        }
        Request::Delete { steam_root, recording, own: ours } => {
            let result = match ours {
                true => disk::delete(&recording, own),
                false if !closed() => Err(STEAM_RUNS.into()),
                false => disk::delete(&recording, &steam(&steam_root)),
            };
            Response::Deleted { key: recording.key(), result: result.inspect_err(|e| tracing::warn!("a recording wasn't deleted: {e}")) }
        }
    }
}

pub(crate) async fn run(me: SteamId, request: Request, out: impl Fn(Response)) {
    let account = model::account_id(me);
    let work = move || answer(request, account, |root| disk::folder(root, account), &own_folder(), || !crate::launch::steam_or_host_running());
    match tokio::task::spawn_blocking(work).await {
        Ok(response) => out(response),
        Err(e) => tracing::warn!("recordings: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use local::recordings::invented;

    #[test]
    fn steams_files_are_only_deleted_while_it_is_closed() {
        let root = std::env::temp_dir().join(format!("aurora-client-recordings-{}", std::process::id()));
        let (steam, own) = (root.join("steam"), root.join("own"));
        invented::video(&steam.join("video/bg_620_20261227_071500"), 1..4, "avc1.640032");
        let ask = |request, closed: bool| answer(request, 0, Path::to_path_buf, &own, move || closed);
        let list = || match ask(Request::List { steam_root: steam.clone() }, false) {
            Response::List { steam, own } => (steam, own),
            other => panic!("{other:?}"),
        };
        let (all, mine) = list();
        assert_eq!((all.len(), mine.len()), (1, 0));
        let Response::Saved(Ok(dir)) = ask(Request::Save { from: Box::new(all[0].clone()), start: 1000, end: 5000, name: "One".into() }, false) else { panic!("not saved") };
        assert!(dir.starts_with(&own));
        let (_, mine) = list();
        assert_eq!((mine[0].length(), mine[0].clip.as_ref().unwrap().name.as_str()), (4000, "One"));
        let delete = |r: &Recording, own, closed| match ask(Request::Delete { steam_root: steam.clone(), recording: Box::new(r.clone()), own }, closed) {
            Response::Deleted { key, result } => {
                assert_eq!(key, r.key());
                result
            }
            other => panic!("{other:?}"),
        };
        assert_eq!(delete(&all[0], false, false), Err(STEAM_RUNS.into()));
        // The own one can go at any time, but not as one of Steam's and the other way round.
        assert!(delete(&mine[0], false, true).is_err() && delete(&all[0], true, true).is_err());
        delete(&mine[0], true, false).unwrap();
        assert_eq!((list().0.len(), list().1.len()), (1, 0));
        delete(&all[0], false, true).unwrap();
        assert!(list().0.is_empty());
        assert!(matches!(ask(Request::List { steam_root: PathBuf::new() }, true), Response::List { steam, .. } if steam.is_empty()), "without a Steam folder");
        let _ = std::fs::remove_dir_all(&root);
    }
}
