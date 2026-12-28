//! What downloads that didn't get to their end have left in the folder of a
//! game. Steam's record only knows the version that was installed before them,
//! so this stands in a file beside it until a download is complete. By it the
//! files of a version that was given up are deleted, and one that has the right
//! size is not taken for the right one. The note can be old, and others use the
//! folder too: only what is known to come from a download goes.

use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::Path;
use crate::download::InstallRequest;

/// A depot and one of its manifests. Steam's `depotcache` has the list of files.
pub(crate) type Version = (u32, u64);

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Traces {
    /// The folder of the game was made for a download, and no record of the game
    /// has been seen since. Files of the versions below come from downloads then.
    #[serde(default)]
    pub fresh: bool,
    /// The versions that were being fetched.
    #[serde(default)]
    pub versions: BTreeSet<Version>,
}

impl Traces {
    pub fn read(library: &Path, app_id: model::AppId) -> Self {
        let traces: Self = crate::offline::read(&local::manage::download_traces(library, app_id)).unwrap_or_default();
        Self { fresh: traces.fresh && !crate::download::recorded_in(library, app_id), ..traces }
    }

    /// Without anything in them there is no file.
    pub fn write(&self, library: &Path, app_id: model::AppId) {
        let path = local::manage::download_traces(library, app_id);
        if *self == Self::default() {
            let _ = std::fs::remove_file(path);
        } else if let Err(e) = serde_json::to_vec(self).map_err(Into::into).and_then(|text| std::fs::write(&path, text)) {
            tracing::warn!("couldn't save {}: {e}", path.display());
        }
    }
}

/// The path of a file as two manifests can be compared by.
pub(crate) fn norm(name: &str) -> String {
    name.replace('\\', "/").to_lowercase()
}

/// Delete the files that only the given up `versions` have, and none of those in
/// `now`. A file with another content is the player's own and stays. Returns the
/// versions that may still be there in part: in a file that both have with another
/// content, or anywhere if nobody can tell which files are theirs alone.
pub(crate) fn clear(req: &InstallRequest, dir: &Path, versions: impl IntoIterator<Item = Version>, now: &[Version], list: &dyn Fn(Version) -> Option<depot::Manifest>) -> BTreeSet<Version> {
    let versions: BTreeSet<Version> = versions.into_iter().filter(|v| !now.contains(v)).collect();
    if versions.is_empty() || local::manage::shares_folder(&req.library, req.app_id, dir) {
        return versions;
    }
    let mut keep: HashMap<String, Vec<u8>> = HashMap::new();
    for version in now {
        // Any installed depot can have a file that a given up one has too.
        let Some(m) = list(*version) else { return versions };
        keep.extend(m.files.into_iter().map(|f| (norm(&f.name), f.sha)));
    }
    let (mut left, mut removed) = (BTreeSet::new(), 0);
    for version in versions {
        let Some(m) = list(version) else {
            left.insert(version);
            continue;
        };
        for f in m.files.iter().filter(|f| !f.directory) {
            match keep.get(&norm(&f.name)) {
                None => removed += usize::from(depot::install::has_entry(dir, f) && depot::install::remove_entry(dir, f)),
                Some(sha) if *sha != f.sha => _ = left.insert(version),
                Some(_) => {}
            }
        }
    }
    tracing::info!("given up: removed {removed} files in {}", dir.display());
    left
}

/// The files that one of the given up `versions` may have left in place of the
/// ones in `wanted`. `None`: it may be any file.
pub(crate) fn suspects(versions: impl IntoIterator<Item = Version>, wanted: &[depot::Manifest], list: &dyn Fn(Version) -> Option<depot::Manifest>) -> Option<HashSet<String>> {
    let wanted: HashMap<String, &[u8]> = wanted.iter().flat_map(|m| &m.files).map(|f| (norm(&f.name), &f.sha[..])).collect();
    let mut out = HashSet::new();
    for version in versions {
        let files = list(version)?.files;
        out.extend(files.iter().map(|f| (norm(&f.name), &f.sha)).filter(|(name, sha)| wanted.get(name).is_some_and(|w| *w != &sha[..])).map(|f| f.0));
    }
    Some(out)
}
