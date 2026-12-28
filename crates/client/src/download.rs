//! Installing and updating games: picks depots, gets keys and manifests
//! through the CM connection, then hands the transfer to the `depot` crate.

use model::{AppId, DownloadPhase, DownloadStatus, OwnedApp};
use crate::given_up::{self, Traces, Version, norm};
use net::{Connection, emsg, eresult};
use proto::*;
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct InstallRequest {
    pub app_id: AppId,
    /// Library folder (the one that contains `steamapps`).
    pub library: PathBuf,
    /// Steam install root (for `depotcache`).
    pub steam_root: PathBuf,
    pub branch: String,
    /// Steam language name, e.g. "english", "russian".
    pub language: String,
    /// The player chose the language for this game, so the files of another one go.
    #[serde(default)]
    pub language_chosen: bool,
    pub skip_dlc: Vec<AppId>,
    /// DLC the user turned on after installing: added on this update.
    #[serde(default)]
    pub add_dlc: Vec<AppId>,
    /// Which build to download: "windows" or "linux". Empty: keep what's
    /// installed (updates), else Windows.
    #[serde(default)]
    pub platform: String,
    /// Which of the common redistributables to add ([`crate::tools`]).
    #[serde(default)]
    pub depots: Vec<u32>,
    /// The game's folder is this download's own: if the player cancels it, also
    /// after it was interrupted and went on, its files go, see [`give_up`].
    #[serde(default)]
    pub fresh: bool,
    /// What it had fetched and what it fetches in all, once it has made room
    /// for another download.
    #[serde(default)]
    pub fetched: (u64, u64),
    /// It took the place of a request for other files, which may have left some.
    #[serde(default)]
    pub recheck: bool,
    /// An update that Aurora queued by itself: it keeps to the hours that were
    /// chosen for them. What the player asks for never waits.
    #[serde(default)]
    pub auto: bool,
    /// It doesn't come next: these hours are over, or automatic updates are off
    /// for this game now. Set in [`crate::Event::DownloadQueue`].
    #[serde(skip)]
    pub waits: bool,
}

/// What the updates that run by themselves keep to, see [`InstallRequest::auto`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UpdateRules {
    /// The hours for them, from and to (0 to 23) on the clock of this computer.
    /// `None`: at any time.
    pub hours: Option<(u8, u8)>,
    /// Whether they go on while a game runs, and the games that differ.
    pub beside: bool,
    pub beside_game: BTreeMap<AppId, bool>,
    /// The games for which [`crate::Command::SetAutoDownloads`] doesn't count:
    /// updated by itself all the same, or only when the player asks.
    pub by_itself: BTreeMap<AppId, bool>,
}

/// Whether updates may start by themselves at `hour`. The hours go from the
/// first up to the second, also past midnight. `None`, or the same hour twice,
/// is the whole day.
pub fn in_hours(hours: Option<(u8, u8)>, hour: u8) -> bool {
    match hours {
        Some((from, to)) if from < to => (from..to).contains(&hour),
        Some((from, to)) if from > to => hour >= from || hour < to,
        _ => true,
    }
}

impl InstallRequest {
    /// Whether it asks for all that `before` did, and maybe for more DLC.
    pub(crate) fn covers(&self, before: &Self) -> bool {
        let of = |r: &Self| (r.branch.clone(), r.platform.clone(), r.language.clone(), r.language_chosen);
        of(self) == of(before) && before.add_dlc.iter().all(|d| self.add_dlc.contains(d)) && self.skip_dlc.iter().all(|d| before.skip_dlc.contains(d))
    }
}

/// The build an install or update downloads: the one asked for, else the
/// one on disk (a Linux install stays Linux), else Windows.
pub fn platform_for<'a>(app: &OwnedApp, req: &'a InstallRequest, installed: &HashSet<u32>) -> &'a str {
    if !req.platform.is_empty() {
        return &req.platform;
    }
    let on = |os: &str| app.depots.iter().any(|d| installed.contains(&d.id) && d.os.split(',').any(|o| o.trim() == os));
    if on("linux") && !on("windows") { "linux" } else { "windows" }
}

/// Does the game have its own depots for `os` (a build for that system)?
pub fn has_build(app: &OwnedApp, os: &str) -> bool {
    app.depots.iter().any(|d| d.dlc_app.is_none() && d.is_global_realm() && !d.manifests.is_empty() && d.os.split(',').any(|o| o.trim() == os))
}

/// "Download high quality audio files", see [`set_high_quality_audio`].
static HIGH_QUALITY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether the lossless files of soundtracks are downloaded as well.
pub fn set_high_quality_audio(on: bool) {
    HIGH_QUALITY.store(on, Ordering::Relaxed);
}

/// Choose the depots a 64-bit install of the chosen build needs (see `platform_for`). `installed` = the
/// depots on disk now (empty for a new install). Like Steam, a new install
/// gets the owned DLC, and an update only keeps the DLC already installed
/// (plus any the user turned on), so owned-but-uninstalled DLC never turns
/// an update into a multi-gigabyte download.
pub fn pick_depots<'a>(app: &'a OwnedApp, owned: &HashSet<AppId>, req: &InstallRequest, installed: &HashSet<u32>) -> Vec<&'a model::DepotInfo> {
    if app.app_id == local::REDISTRIBUTABLES && !(req.depots.is_empty() && installed.is_empty()) {
        // Each depot is another one of them: those asked for, and the ones
        // that are there. The library's Install names none and gets them all.
        return app.depots.iter().filter(|d| (req.depots.contains(&d.id) || installed.contains(&d.id)) && !d.manifests.is_empty()).collect();
    }
    let platform = platform_for(app, req, installed);
    let os_ok = |d: &&model::DepotInfo| d.os.is_empty() || d.os.split(',').any(|o| o.trim() == platform);
    let lang_ok = |d: &&model::DepotInfo| d.language.is_empty() || d.language == req.language;
    // An update keeps every depot already installed (its language, 32 or
    // 64-bit), like Steam; the OS/language/arch choice is for new content.
    // Only a language that the player chose replaces another one.
    let was = |d: &&model::DepotInfo| installed.contains(&d.id) && (lang_ok(d) || !req.language_chosen);
    let has_part = |dlc| app.depots.iter().any(|d| d.dlc_app == Some(dlc) && installed.contains(&d.id));
    let base_ok = |d: &&model::DepotInfo| (!d.high_quality || HIGH_QUALITY.load(Ordering::Relaxed) || was(d)) && !d.low_violence && !d.shared_install && d.is_global_realm() && !d.manifests.is_empty();
    let dlc_ok = |d: &&model::DepotInfo| match d.dlc_app {
        Some(dlc) => owned.contains(&dlc) && !req.skip_dlc.contains(&dlc) && (installed.is_empty() || was(d) || req.add_dlc.contains(&dlc) || req.language_chosen && has_part(dlc)),
        None => true,
    };
    let mut out: Vec<&model::DepotInfo> = app
        .depots
        .iter()
        .filter(|d| was(d) || (os_ok(d) && lang_ok(d)))
        .filter(base_ok)
        .filter(dlc_ok)
        .collect();
    // Prefer 64-bit depots when both exist (but never drop an installed one).
    let has64 = out.iter().any(|d| d.arch == "64");
    if has64 {
        out.retain(|d| d.arch != "32" || was(d));
    }
    // Fall back to English content if the chosen language has none.
    if out.iter().all(|d| d.language.is_empty()) && req.language != "english" {
        let extra: Vec<&model::DepotInfo> = app
            .depots
            .iter()
            .filter(os_ok)
            .filter(base_ok)
            .filter(dlc_ok)
            .filter(|d| d.language == "english")
            .collect();
        out.extend(extra);
    }
    out
}

/// The depots that `req` takes, with what is on the disk now.
pub(crate) fn depots_of(app: &OwnedApp, owned: &HashSet<AppId>, req: &InstallRequest) -> HashSet<u32> {
    let on_disk = installed_manifests(req).into_iter().map(|d| d.0).collect();
    pick_depots(app, owned, req, &on_disk).iter().map(|d| d.id).collect()
}

/// Depots installed before that should be removed on this update: DLC the user
/// turned off / no longer owns, a language they replaced, or depots restricted
/// to another Steam realm (such as Steam China depots installed by an older
/// version). Anything else not picked (e.g. unknown to Steam's current app
/// info) is left alone.
fn dropped_depots(app: &OwnedApp, owned: &HashSet<AppId>, req: &InstallRequest, old: &[(u32, u64)], picked: &HashSet<u32>) -> Vec<(u32, u64)> {
    old.iter()
        .filter(|(d, _)| !picked.contains(d))
        .filter(|(d, _)| {
            app.depots.iter().find(|x| x.id == *d).is_some_and(|x| {
                let replaced = req.language_chosen && !x.language.is_empty() && x.language != req.language;
                replaced || !x.is_global_realm() || x.dlc_app.is_some_and(|dlc| req.skip_dlc.contains(&dlc) || !owned.contains(&dlc))
            })
        })
        .copied()
        .collect()
}

pub async fn content_servers(conn: &Connection, cell_id: u32) -> Result<Vec<depot::Server>, String> {
    let r: CContentServerDirectoryGetServersForSteamPipeResponse = conn
        .call(
            "ContentServerDirectory.GetServersForSteamPipe#1",
            &CContentServerDirectoryGetServersForSteamPipeRequest { cell_id: Some(cell_id), max_servers: Some(20), ..Default::default() },
        )
        .await
        .map_err(|e| e.to_string())?;
    Ok(r.servers
        .into_iter()
        .filter(|s| matches!(s.r#type(), "SteamCache" | "CDN"))
        .map(|s| depot::Server {
            host: if s.vhost().is_empty() { s.host().to_string() } else { s.vhost().to_string() },
            https: !s.https_support().is_empty() && !s.https_support().eq_ignore_ascii_case("none"),
            load: s.weighted_load(),
        })
        .filter(|s| s.https && depot::cdn::valid_host(&s.host))
        .collect())
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum DepotKeyError {
    #[error("your license doesn't include depot {0}")]
    Excluded(u32),
    #[error("{0}")]
    Failed(String),
}

pub(crate) async fn depot_key(conn: &Connection, app: AppId, depot: u32) -> Result<Vec<u8>, DepotKeyError> {
    let reply = conn
        .request(emsg::CLIENT_GET_DEPOT_DECRYPTION_KEY, &CMsgClientGetDepotDecryptionKey { depot_id: Some(depot), app_id: Some(app) })
        .await
        .map_err(|e| DepotKeyError::Failed(e.to_string()))?;
    let r: CMsgClientGetDepotDecryptionKeyResponse = reply.body().map_err(|e| DepotKeyError::Failed(e.to_string()))?;
    classify_depot_key(r, depot)
}

fn classify_depot_key(r: CMsgClientGetDepotDecryptionKeyResponse, depot: u32) -> Result<Vec<u8>, DepotKeyError> {
    if r.depot_id.is_some_and(|id| id != depot) {
        return Err(DepotKeyError::Failed(format!("depot {depot}: mismatched response")));
    }
    if r.eresult() == eresult::ACCESS_DENIED {
        // For content this means the license doesn't include this depot
        // (optional content, another region's files, a DLC you don't own).
        return Err(DepotKeyError::Excluded(depot));
    }
    if r.eresult() != eresult::OK {
        return Err(DepotKeyError::Failed(eresult::describe(r.eresult(), &format!("depot {depot}"))));
    }
    if r.depot_encryption_key().len() != 32 {
        return Err(DepotKeyError::Failed(format!("depot {depot}: invalid key length")));
    }
    Ok(r.depot_encryption_key().to_vec())
}

pub(crate) async fn request_code(conn: &Connection, app: AppId, depot: u32, gid: u64, branch: &str) -> net::Result<u64> {
    conn.call::<_, CContentServerDirectoryGetManifestRequestCodeResponse>(
        "ContentServerDirectory.GetManifestRequestCode#1",
        &CContentServerDirectoryGetManifestRequestCodeRequest {
            app_id: Some(app),
            depot_id: Some(depot),
            manifest_id: Some(gid),
            app_branch: Some(branch.to_string()),
            branch_password_hash: None,
        },
    )
    .await
    .map(|r| r.manifest_request_code())
}

/// Read what's installed now: depot -> manifest id (from the app manifest).
fn installed_manifests(req: &InstallRequest) -> Vec<(u32, u64)> {
    let path = req.library.join("steamapps").join(format!("appmanifest_{}.acf", req.app_id));
    let Ok(text) = std::fs::read_to_string(path) else { return Vec::new() };
    let Ok(doc) = vdf::parse(&text) else { return Vec::new() };
    doc.path(&["AppState", "InstalledDepots"])
        .map(|d| d.iter().filter_map(|(k, v)| Some((k.parse().ok()?, v.as_obj()?.u64("manifest")?))).collect())
        .unwrap_or_default()
}

/// Whether an app manifest says that the game is in this library.
pub(crate) fn recorded(req: &InstallRequest) -> bool {
    recorded_in(&req.library, req.app_id)
}

pub(crate) fn recorded_in(library: &Path, app_id: AppId) -> bool {
    library.join("steamapps").join(format!("appmanifest_{app_id}.acf")).exists()
}

/// For an update that has waited: go on in the library that has the game now, as
/// it may have been moved. True if it was, `None` when the game has gone. While
/// the drive of its library isn't there nothing is known about it.
pub(crate) fn follow(req: &mut InstallRequest) -> Option<bool> {
    if recorded(req) {
        return Some(false);
    }
    let mut libraries = local::library_folders(&req.steam_root).unwrap_or_default().into_iter().chain(local::extra_libraries());
    if let Some(library) = libraries.find(|l| recorded_in(l, req.app_id)) {
        req.library = library;
        return Some(true);
    }
    (!req.library.join("steamapps").is_dir()).then_some(false)
}

/// Whether an update that has waited is still to be done: the official client may
/// have done it since. Yes, as long as the record of the game can't be read.
pub(crate) fn still_due(req: &InstallRequest, app: &OwnedApp) -> bool {
    local::installed_in(&req.library, req.app_id).is_none_or(|g| if crate::tools::is_tool(app) { crate::tools::outdated(&g, Some(app)) } else { g.state != model::InstallState::Installed })
}

/// The folder of the game that `req` installs or updates.
pub(crate) fn game_folder(req: &InstallRequest, app: &OwnedApp) -> Result<PathBuf, String> {
    let folder = install_folder_name(app)?;
    Ok(content_dir(&req.library, app, &folder).join(folder))
}

/// The folder of a library that gets the folder of `app`.
fn content_dir(library: &Path, app: &OwnedApp, folder: &str) -> PathBuf {
    local::content_dir(library, app.app_id, folder, Some(app.kind == "music"))
}

/// Bytes that a new install puts on the disk.
/// shortcut: Steam's app info has no size of the download itself, which is
/// smaller. It is known once the download has begun.
pub fn install_size(app: &OwnedApp, owned: &HashSet<AppId>, req: &InstallRequest) -> u64 {
    pick_depots(app, owned, req, &HashSet::new()).iter().filter_map(|d| d.manifest(&req.branch)).map(|(_, size)| size).sum()
}

pub fn status(app_id: AppId, p: &depot::Progress, speed: u64) -> DownloadStatus {
    let before = p.fetched_before.load(Ordering::Relaxed);
    DownloadStatus {
        app_id,
        phase: match p.phase() {
            depot::Phase::Preparing => DownloadPhase::Preparing,
            depot::Phase::Checking => DownloadPhase::Checking,
            depot::Phase::Downloading => DownloadPhase::Downloading,
            depot::Phase::Finishing => DownloadPhase::Finishing,
            depot::Phase::Done => DownloadPhase::Done,
        },
        downloaded: p.downloaded.load(Ordering::Relaxed) + before,
        download_total: p.download_total.load(Ordering::Relaxed) + before,
        disk_done: p.disk_done.load(Ordering::Relaxed),
        disk_total: p.disk_total.load(Ordering::Relaxed),
        speed,
        paused: p.paused.load(Ordering::Relaxed),
        error: None,
        reused: 0,
        notes: p.notes.lock().map(|n| n.clone()).unwrap_or_default(),
        install_dir: None,
        disk_speed: 0,
        ended: None,
        from_cache: p.from_cache.load(Ordering::Relaxed),
    }
}

pub(crate) fn install_folder_name(app: &OwnedApp) -> Result<String, String> {
    if !app.install_dir.is_empty() {
        return depot::install::validate_folder_name(&app.install_dir).map_err(|e| e.to_string());
    }
    if app.name.is_empty() || app.name == "." || app.name == ".." || app.name.contains(['/', '\\', '\0']) {
        return Err(format!("unsafe app folder name: {:?}", app.name));
    }
    let sanitized: String = app
        .name
        .chars()
        .map(|c| if matches!(c, ':' | '*' | '?' | '"' | '<' | '>' | '|') || (c as u32) < 0x20 { '_' } else { c })
        .collect();
    let trimmed = sanitized.trim_end_matches([' ', '.']);
    depot::install::validate_folder_name(trimmed).map_err(|e| e.to_string())
}

/// The first of these libraries in which the folder of this game has files. An
/// install there keeps those that are right and fetches the rest.
pub fn library_with_files<'a>(app: &OwnedApp, libraries: impl IntoIterator<Item = &'a PathBuf>) -> Option<&'a PathBuf> {
    let folder = install_folder_name(app).ok()?;
    let has_files = |l: &&PathBuf| std::fs::read_dir(content_dir(l, app, &folder).join(&folder)).is_ok_and(|mut files| files.next().is_some());
    libraries.into_iter().find(has_files)
}

/// How a download ends that makes room for another one. It is in the queue
/// again by then, and its files stay.
pub(crate) const SET_ASIDE: &str = "set aside";

/// Run one install/update to completion.
pub async fn run(
    conn: Connection,
    app: OwnedApp,
    owned: HashSet<AppId>,
    req: InstallRequest,
    cell_id: u32,
    preferred_host: Option<String>,
    owner: u64,
    progress: Arc<depot::Progress>,
) -> Result<depot::Report, String> {
    progress.set_phase(depot::Phase::Preparing);
    let tool = crate::tools::is_tool(&app);
    let folder = install_folder_name(&app)?;
    let common = content_dir(&req.library, &app, &folder);
    let dir = depot::install::resolve_inside(&common, &folder).map_err(|e| e.to_string())?;
    let old = installed_manifests(&req);
    let on_disk: HashSet<u32> = old.iter().map(|(d, _)| *d).collect();
    let depots = pick_depots(&app, &owned, &req, &on_disk);
    if depots.is_empty() {
        let system = if platform_for(&app, &req, &on_disk) == "linux" { "Linux" } else { "Windows" };
        return Err(format!("{} has no downloadable content for {system}", app.name));
    }
    let mut cdn = depot::Cdn::new(content_servers(&conn, cell_id).await?);
    if let Some(host) = preferred_host {
        cdn = cdn.prefer(&host);
    }
    let cdn = Arc::new(cdn.find_cache().await);
    if cdn.server_count() == 0 {
        return Err("Steam returned no HTTPS content servers".into());
    }
    cdn.rank().await;

    let mut jobs = Vec::new();
    let mut installed = Vec::new();
    // Installed depots left untouched this time (couldn't get their key).
    let mut kept: Vec<(u32, u64, u64, Option<AppId>)> = Vec::new();
    let picked: HashSet<u32> = depots.iter().map(|d| d.id).collect();
    for d in depots {
        let Some((gid, size)) = d.manifest(&req.branch) else { continue };
        let owner_app = d.from_app.unwrap_or(app.app_id);
        let key = match depot_key(&conn, owner_app, d.id).await {
            Ok(k) => k,
            Err(DepotKeyError::Failed(e)) => return Err(e),
            // Without one of its parts a tool doesn't work.
            Err(DepotKeyError::Excluded(_)) if tool => return Err(crate::tools::REFUSED.into()),
            Err(e @ DepotKeyError::Excluded(_)) => {
                // Usually a depot this account doesn't own (optional content);
                // Steam's client skips these too. Shown on the Downloads page.
                tracing::info!("skipping depot {}: {e}", d.id);
                if let Ok(mut n) = progress.notes.lock() {
                    n.push(e.to_string());
                }
                // Already installed: keep it (and its record) as it is.
                if let Some((_, m)) = old.iter().find(|(dep, _)| *dep == d.id) {
                    kept.push((d.id, *m, 0, d.dlc_app));
                }
                continue;
            }
        };
        let code = request_code(&conn, owner_app, d.id, gid, &req.branch).await;
        // When Steam gives no code, the content servers refuse the manifest.
        let refused = matches!(code, Ok(0) | Err(net::Error::EResult(eresult::ACCESS_DENIED, _)));
        let raw = cdn.manifest(d.id, gid, code.unwrap_or(0)).await.map_err(|e| if tool && refused { crate::tools::REFUSED.into() } else { e.to_string() })?;
        let mut manifest = depot::Manifest::from_cdn(&raw).map_err(|e| e.to_string())?;
        manifest.decrypt_names(&key).map_err(|e| e.to_string())?;
        let old_manifest = old
            .iter()
            .find(|(dep, _)| *dep == d.id)
            .and_then(|(dep, m)| std::fs::read(req.steam_root.join("depotcache").join(format!("{dep}_{m}.manifest"))).ok())
            .and_then(|b| depot::Manifest::parse(&b).ok());
        installed.push((d.id, gid, size.max(manifest.original_size), d.dlc_app));
        jobs.push(depot::DepotJob { depot: d.id, manifest, key, old: old_manifest });
    }
    if jobs.is_empty() {
        return Err("This account can't download any of this game's content".into());
    }

    // Make sure it fits (a rough upper bound: the full new size).
    let need: u64 = jobs.iter().map(|j| j.manifest.original_size).sum();
    check_size(need, old.is_empty(), fs4::available_space(&req.library).ok().map(|free| free + dir_size(&dir)))?;

    let manifests: Vec<depot::Manifest> = jobs.iter().map(|j| j.manifest.clone()).collect();
    let dropped = dropped_depots(&app, &owned, &req, &old, &picked);
    // Installed depots neither updated nor removed keep their record.
    for (d, m) in &old {
        if !picked.contains(d) && !dropped.iter().any(|(x, _)| x == d) {
            kept.push((*d, *m, 0, app.depots.iter().find(|x| x.id == *d).and_then(|x| x.dlc_app)));
        }
    }
    installed.extend(kept.iter().copied());
    // Earlier downloads may have ended halfway, and so may this one.
    let before = Traces::read(&req.library, req.app_id);
    let cache = req.steam_root.join("depotcache");
    let _ = std::fs::create_dir_all(&cache);
    for m in &manifests {
        cache_manifest(&cache, m);
    }
    let list = |v: Version| manifests.iter().find(|m| (m.depot, m.gid) == v).cloned().or_else(|| cached(&cache, v));
    let wanted: BTreeSet<Version> = manifests.iter().map(|m| (m.depot, m.gid)).collect();
    let given_up = || before.versions.difference(&wanted).copied();
    let suspects = given_up::suspects(given_up().filter(|v| !old.contains(v)), &manifests, &list);
    // A new install creates its folder; an update writes into the game's.
    let made = vacant(&dir);
    let fresh = (req.fresh || before.fresh || made) && !recorded(&req);
    progress.fresh.store(fresh, Ordering::Relaxed);
    // Files of the language that goes may stand in place of the game's own.
    let other_language = dropped.iter().any(|(id, _)| app.depots.iter().any(|d| d.id == *id && !d.language.is_empty()));
    progress.recheck.store(req.recheck || other_language || suspects.is_none(), Ordering::Relaxed);
    *progress.suspects.lock().unwrap() = suspects.unwrap_or_default();
    let traces = Traces { fresh, versions: before.versions.union(&wanted).copied().collect() };
    traces.write(&req.library, req.app_id);
    let report = match depot::install(cdn, &dir, jobs, progress.clone()).await {
        Ok(r) => r,
        Err(depot::Error::Cancelled) if progress.set_aside.load(Ordering::Relaxed) => {
            if let Some(next) = &*progress.next.lock().unwrap() {
                // Another choice takes the place of this one.
                let dropped = wanted.iter().copied().filter(|(d, _)| !next.contains(d) && !on_disk.contains(d));
                tokio::task::block_in_place(|| given_up::clear(&req, &dir, dropped, &old, &list));
            }
            return Err(SET_ASIDE.into());
        }
        Err(depot::Error::Cancelled) => {
            tokio::task::block_in_place(|| give_up(&req, &dir, made, traces, &old, &list));
            return Err(depot::Error::Cancelled.to_string());
        }
        Err(e) => return Err(e.to_string()),
    };
    // Without them a tool doesn't work. A game is installed all the same.
    if tool && report.unlinked > 0 {
        return Err("Some symbolic links of this tool couldn't be made, so its installation isn't complete. The log names them.".into());
    }

    // Leftovers of earlier interrupted attempts are junk once it's complete.
    remove_unfinished(&req, &dir, false);
    if !dropped.is_empty() {
        remove_dropped(&req, &dir, &dropped, &manifests);
    }
    let here: Vec<Version> = installed.iter().map(|(depot, gid, ..)| (*depot, *gid)).collect();
    given_up::clear(&req, &dir, given_up(), &here, &list);
    // Leave the same records Steam does, so both clients agree.
    let scripts = install_scripts(&req, &manifests, &kept);
    write_app_manifest(&req, &app, &folder, &installed, &scripts, need, owner).map_err(|e| e.to_string())?;
    Traces::default().write(&req.library, req.app_id);
    Ok(report)
}

/// The list of files of a version that was downloaded once.
fn cached(cache: &Path, (depot, gid): Version) -> Option<depot::Manifest> {
    depot::Manifest::parse(&std::fs::read(cache.join(format!("{depot}_{gid}.manifest"))).ok()?).ok()
}

/// Keep a manifest in Steam's `depotcache`. One that is there already is
/// Steam's own or as good, unless an older version of Aurora wrote it: those
/// lack the time the manifest was made, among other things.
fn cache_manifest(cache: &Path, m: &depot::Manifest) {
    let path = cache.join(format!("{}_{}.manifest", m.depot, m.gid));
    if !std::fs::read(&path).is_ok_and(|b| depot::Manifest::parse(&b).is_ok_and(|there| there.created != 0)) {
        let _ = std::fs::write(path, m.to_bytes());
    }
}

/// Whether `need` bytes are something to install, and fit into `room`. A new
/// install of nothing would show the game as installed, and it wouldn't start.
fn check_size(need: u64, new: bool, room: Option<u64>) -> Result<(), String> {
    if need == 0 && new {
        return Err("Steam has no files of this version of the game for your account. If the game has a version for the other system (Windows or Linux), install that one.".into());
    }
    match room {
        Some(room) if need > room => Err(format!("Not enough disk space: needs {} MB more", (need - room) / 1_048_576)),
        _ => Ok(()),
    }
}

/// Delete the files of depots that are no longer installed (a DLC turned
/// off), except files another installed depot still has.
fn remove_dropped(req: &InstallRequest, dir: &Path, dropped: &[(u32, u64)], kept: &[depot::Manifest]) {
    let keep: HashSet<String> = kept.iter().flat_map(|m| m.files.iter().map(|f| norm(&f.name))).collect();
    let cache = req.steam_root.join("depotcache");
    for (depot, gid) in dropped {
        let Some(m) = cached(&cache, (*depot, *gid)) else {
            tracing::warn!("depot {depot} dropped but its manifest isn't cached; its files stay");
            continue;
        };
        let mut removed = 0;
        for f in m.files.iter().filter(|f| !f.directory) {
            if keep.contains(&norm(&f.name)) {
                continue;
            }
            removed += usize::from(depot::install::remove_entry(dir, f));
        }
        tracing::info!("depot {depot} no longer installed: removed {removed} files");
    }
}

/// Whether there is nothing in a folder, or no folder.
pub(crate) fn vacant(dir: &Path) -> bool {
    match std::fs::read_dir(dir) {
        Ok(mut files) => files.next().is_none(),
        Err(e) => e.kind() == std::io::ErrorKind::NotFound,
    }
}

/// A download is given up. The folder that it has `made` goes. Any other keeps
/// what neither this download nor an earlier one has brought.
fn give_up(req: &InstallRequest, dir: &Path, made: bool, traces: Traces, old: &[Version], list: &dyn Fn(Version) -> Option<depot::Manifest>) {
    // The official client may have installed the game in the meantime, or another
    // one into the same folder.
    let fresh = traces.fresh && !recorded(req);
    let own = fresh && !local::manage::shares_folder(&req.library, req.app_id, dir);
    // Unfinished files are reserved at full size: give the space back.
    remove_unfinished(req, dir, own && made);
    let versions = if own && made {
        BTreeSet::new()
    } else if old.is_empty() && !fresh {
        // The files may have been there before, or the official client is at work.
        traces.versions
    } else {
        // What the installed version has too can't be put right without its files.
        given_up::clear(req, dir, traces.versions, old, list)
    };
    if own && std::fs::symlink_metadata(dir).is_ok_and(|m| m.is_dir()) {
        let _ = depot::install::remove_empty(dir);
    }
    Traces { fresh: fresh && !versions.is_empty(), versions }.write(&req.library, req.app_id);
}

/// Give up a download that isn't running: it made room for another one or has
/// failed, and was then taken off the list.
pub(crate) fn discard(req: &InstallRequest, app: &OwnedApp) {
    match game_folder(req, app) {
        Ok(dir) => {
            let traces = Traces::read(&req.library, req.app_id);
            let cache = req.steam_root.join("depotcache");
            give_up(req, &dir, false, Traces { fresh: req.fresh || traces.fresh, ..traces }, &installed_manifests(req), &|v| cached(&cache, v));
        }
        Err(e) => tracing::warn!("removed from the list: {e}"),
    }
}

/// After a cancelled download: delete the folder that it has made (`fresh`), or
/// just the unfinished `*.sirpart` files (the game stays playable).
fn remove_unfinished(req: &InstallRequest, dir: &Path, fresh: bool) {
    // Only ever inside <library>/steamapps/common/<game>, or music/<soundtrack>.
    let common = req.library.join("steamapps").join(local::content_folder(dir));
    if let Err(e) = local::validate_common_child(&common, dir) {
        tracing::warn!("cancelled: {e}");
        return;
    }
    let Ok(common_meta) = std::fs::symlink_metadata(&common) else {
        return;
    };
    if local::is_symlink_or_reparse(&common_meta) || !common_meta.is_dir() {
        tracing::warn!("cancelled: refusing symlink or non-directory {}", common.display());
        return;
    }
    let dir_meta = match std::fs::symlink_metadata(dir) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return,
        Err(e) => {
            tracing::warn!("cancelled: couldn't inspect {}: {e}", dir.display());
            return;
        }
    };
    if local::is_symlink_or_reparse(&dir_meta) {
        if fresh {
            match local::unlink_symlink_or_junction(dir, &dir_meta) {
                Ok(()) => tracing::info!("cancelled: unlinked symlink {}", dir.display()),
                Err(e) => tracing::warn!("cancelled: couldn't unlink {}: {e}", dir.display()),
            }
        } else {
            tracing::warn!("cancelled: refusing to walk symlink {}", dir.display());
        }
        return;
    }
    if !dir_meta.is_dir() {
        return;
    }
    let (Ok(canon_common), Ok(canon_dir)) = (common.canonicalize(), dir.canonicalize()) else {
        tracing::warn!("cancelled: couldn't canonicalize {}", dir.display());
        return;
    };
    if canon_dir == canon_common || canon_dir.parent() != Some(canon_common.as_path()) {
        tracing::warn!("cancelled: refusing {} outside {}", dir.display(), common.display());
        return;
    }
    if fresh {
        match std::fs::remove_dir_all(dir) {
            Ok(()) => tracing::info!("cancelled: removed {}", dir.display()),
            Err(e) => tracing::warn!("cancelled: couldn't remove {}: {e}", dir.display()),
        }
        return;
    }
    let mut stack = vec![dir.to_path_buf()];
    let mut freed = 0u64;
    while let Some(d) = stack.pop() {
        let Ok(dm) = std::fs::symlink_metadata(&d) else { continue };
        if local::is_symlink_or_reparse(&dm) || !dm.is_dir() {
            continue;
        }
        let Ok(entries) = std::fs::read_dir(&d) else { continue };
        for e in entries.flatten() {
            let path = e.path();
            let Ok(em) = std::fs::symlink_metadata(&path) else { continue };
            if local::is_symlink_or_reparse(&em) {
                continue;
            }
            if em.is_dir() {
                stack.push(path);
            } else if path.extension().is_some_and(|x| x == "sirpart") {
                freed += em.len();
                let _ = std::fs::remove_file(&path);
            }
        }
    }
    tracing::info!("cancelled: removed {} MB of unfinished files in {}", freed / 1_048_576, dir.display());
}

/// What the folder of a game holds in this library. An install there takes that
/// much less room, see [`check_size`].
pub fn size_there(app: &OwnedApp, library: &Path) -> u64 {
    install_folder_name(app).map_or(0, |folder| dir_size(&content_dir(library, app, &folder).join(&folder)))
}

fn dir_size(dir: &Path) -> u64 {
    let mut total = 0;
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&d) else { continue };
        for e in entries.flatten() {
            match e.metadata() {
                Ok(m) if m.is_dir() => stack.push(e.path()),
                Ok(m) => total += m.len(),
                Err(_) => {}
            }
        }
    }
    total
}

/// Each depot's install script, as Steam lists them in the app manifest. It
/// runs the scripts of the redistributables from there.
fn install_scripts(req: &InstallRequest, manifests: &[depot::Manifest], kept: &[(u32, u64, u64, Option<AppId>)]) -> vdf::Obj {
    let path = req.library.join("steamapps").join(format!("appmanifest_{}.acf", req.app_id));
    let old = std::fs::read_to_string(path).ok().and_then(|t| vdf::parse(&t).ok());
    let old = old.as_ref().and_then(|d| d.path(&["AppState", "InstallScripts"]));
    let mut scripts: Vec<(u32, String)> = manifests
        .iter()
        .filter_map(|m| Some((m.depot, m.files.iter().find(|f| f.install_script)?.name.replace('/', "\\"))))
        .chain(kept.iter().filter_map(|(d, ..)| Some((*d, old?.str(&d.to_string())?.to_string()))))
        .collect();
    scripts.sort();
    scripts.into_iter().fold(vdf::Obj::default(), |o, (depot, script)| o.with(&depot.to_string(), script))
}

fn write_app_manifest(req: &InstallRequest, app: &OwnedApp, install_dir: &str, depots: &[(u32, u64, u64, Option<AppId>)], scripts: &vdf::Obj, size: u64, owner: u64) -> std::io::Result<()> {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let build = app.branches.iter().find(|b| b.name == req.branch).map(|b| b.build_id).unwrap_or(0);
    let mut installed = vdf::Obj::default();
    for (depot, gid, size, dlc) in depots {
        let mut d = vdf::Obj::default().with("manifest", gid.to_string()).with("size", size.to_string());
        if let Some(dlc) = dlc {
            d = d.with("dlcappid", dlc.to_string());
        }
        installed = installed.with_obj(&depot.to_string(), d);
    }
    let mut user = vdf::Obj::default();
    // Steam's tools have no language.
    if !crate::tools::is_tool(app) {
        user = user.with("language", &req.language);
    }
    if req.branch != "public" {
        user = user.with("BetaKey", &req.branch);
    }
    let path = req.library.join("steamapps").join(format!("appmanifest_{}.acf", app.app_id));
    // The player's choices and the last start, as Steam or we wrote them before.
    let old = std::fs::read_to_string(&path).ok().and_then(|t| vdf::parse(&t).ok());
    let old = |key: &str| old.as_ref().and_then(|d| d.obj("AppState")?.str(key));
    let mut state = vdf::Obj::default().with("appid", app.app_id.to_string()).with("universe", "1");
    if let Some(launcher) = old("LauncherPath") {
        state = state.with("LauncherPath", launcher);
    }
    state = state
        .with("name", &app.name)
        .with("StateFlags", "4")
        .with("installdir", install_dir)
        .with("LastUpdated", now.to_string())
        .with("LastPlayed", old("LastPlayed").unwrap_or("0"))
        .with("SizeOnDisk", size.to_string())
        .with("StagingSize", "0")
        .with("buildid", build.to_string())
        .with("LastOwner", owner.to_string())
        .with("UpdateResult", "0")
        .with("BytesToDownload", "0")
        .with("BytesDownloaded", "0")
        .with("BytesToStage", "0")
        .with("BytesStaged", "0")
        .with("TargetBuildID", build.to_string())
        .with("AutoUpdateBehavior", old("AutoUpdateBehavior").unwrap_or("0"))
        .with("AllowOtherDownloadsWhileRunning", old("AllowOtherDownloadsWhileRunning").unwrap_or("0"))
        .with("ScheduledAutoUpdate", "0")
        .with_obj("InstalledDepots", installed);
    if !scripts.0.is_empty() {
        state = state.with_obj("InstallScripts", scripts.clone());
    }
    let state = state.with_obj("UserConfig", user.clone()).with_obj("MountedConfig", user);
    let doc = vdf::Obj::default().with_obj("AppState", state);
    // Never half a file under the name that both clients read.
    let tmp = path.with_extension("acf.tmp");
    std::fs::write(&tmp, vdf::write(&doc)).and_then(|()| std::fs::rename(&tmp, &path)).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_soundtrack_goes_to_the_music_folder_without_its_lossless_files() {
        let library = std::env::temp_dir().join(format!("sir-music-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&library);
        std::fs::create_dir_all(library.join("steamapps").join("common")).unwrap();
        let depot = |id, high_quality| model::DepotInfo { id, high_quality, manifests: vec![("public".into(), 1, 5)], ..Default::default() };
        let app = OwnedApp { app_id: 1, name: "Songs".into(), install_dir: "Songs".into(), kind: "music".into(), depots: vec![depot(2, false), depot(3, true)], ..Default::default() };
        let req = InstallRequest { app_id: 1, library: library.clone(), language: "english".into(), ..Default::default() };
        let picked = |installed: &[u32]| pick_depots(&app, &HashSet::new(), &req, &installed.iter().copied().collect()).iter().map(|d| d.id).collect::<Vec<_>>();
        assert_eq!((picked(&[]), picked(&[2, 3])), (vec![2], vec![2, 3]));
        assert_eq!(game_folder(&req, &app).unwrap(), library.join("steamapps/music/Songs"));
        assert_eq!(game_folder(&req, &OwnedApp { kind: "game".into(), ..app.clone() }).unwrap(), library.join("steamapps/common/Songs"));
        // The folder of a game with the same name is not for it.
        std::fs::create_dir_all(library.join("steamapps/common/Songs")).unwrap();
        assert_eq!(game_folder(&req, &app).unwrap(), library.join("steamapps/music/Songs"));
        // One that an earlier version put with the games stays there.
        let record = |id: u32| std::fs::write(library.join(format!("steamapps/appmanifest_{id}.acf")), format!(r#""AppState" {{ "appid" "{id}" "installdir" "Songs" }}"#)).unwrap();
        record(1);
        assert_eq!(game_folder(&req, &app).unwrap(), library.join("steamapps/common/Songs"));
        record(2);
        assert_eq!(game_folder(&req, &app).unwrap(), library.join("steamapps/music/Songs"));
        let _ = std::fs::remove_dir_all(&library);
    }

    #[test]
    fn only_confirmed_key_denials_exclude_depots() {
        let reply = |result, len| CMsgClientGetDepotDecryptionKeyResponse {
            eresult: result, depot_id: Some(42), depot_encryption_key: Some(vec![0; len]),
        };
        assert!(matches!(classify_depot_key(reply(Some(eresult::ACCESS_DENIED), 0), 42), Err(DepotKeyError::Excluded(42))));
        for response in [reply(None, 0), reply(Some(2), 0), reply(Some(eresult::OK), 12)] {
            assert!(matches!(classify_depot_key(response, 42), Err(DepotKeyError::Failed(_))));
        }
        assert!(matches!(classify_depot_key(reply(Some(eresult::ACCESS_DENIED), 0), 1), Err(DepotKeyError::Failed(_))));
        assert!(classify_depot_key(reply(Some(eresult::OK), 32), 42).is_ok());
    }

    #[test]
    fn picks_windows_64bit_language_depots() {
        let d = |id, os: &str, arch: &str, lang: &str, dlc: Option<u32>| model::DepotInfo {
            id,
            os: os.into(),
            arch: arch.into(),
            language: lang.into(),
            dlc_app: dlc,
            manifests: vec![("public".into(), 1, 1)],
            ..Default::default()
        };
        let app = OwnedApp {
            app_id: 10,
            depots: vec![d(11, "windows", "64", "", None), d(12, "windows", "32", "", None), d(13, "linux", "", "", None), d(14, "", "", "german", None), d(15, "windows", "", "", Some(99))],
            ..Default::default()
        };
        let req = InstallRequest { app_id: 10, library: ".".into(), steam_root: ".".into(), branch: "public".into(), language: "english".into(), skip_dlc: vec![], add_dlc: vec![], platform: String::new(), depots: vec![], ..Default::default() };
        let fresh = HashSet::new();
        let ids: Vec<u32> = pick_depots(&app, &HashSet::new(), &req, &fresh).iter().map(|d| d.id).collect();
        assert_eq!(ids, vec![11]);
        let owned: HashSet<u32> = [99].into_iter().collect();
        // A new install gets the owned DLC.
        let ids: Vec<u32> = pick_depots(&app, &owned, &req, &fresh).iter().map(|d| d.id).collect();
        assert_eq!(ids, vec![11, 15]);
        // An update of an install without it doesn't add it...
        let installed: HashSet<u32> = [11].into_iter().collect();
        let ids: Vec<u32> = pick_depots(&app, &owned, &req, &installed).iter().map(|d| d.id).collect();
        assert_eq!(ids, vec![11]);
        // ...unless the user turned it on.
        let on = InstallRequest { add_dlc: vec![99], ..req.clone() };
        let ids: Vec<u32> = pick_depots(&app, &owned, &on, &installed).iter().map(|d| d.id).collect();
        assert_eq!(ids, vec![11, 15]);
        // Installed DLC stays, and goes when turned off.
        let both: HashSet<u32> = [11, 15].into_iter().collect();
        assert_eq!(pick_depots(&app, &owned, &req, &both).len(), 2);
        let off = InstallRequest { skip_dlc: vec![99], ..req.clone() };
        assert_eq!(pick_depots(&app, &owned, &off, &both).iter().map(|d| d.id).collect::<Vec<_>>(), vec![11]);
        // An update keeps an installed depot in another language, or 32-bit.
        let ru = InstallRequest { language: "russian".into(), ..req.clone() };
        let with_lang: HashSet<u32> = [11, 14].into_iter().collect();
        let ids: Vec<u32> = pick_depots(&app, &HashSet::new(), &ru, &with_lang).iter().map(|d| d.id).collect();
        assert!(ids.contains(&14), "kept the installed german depot: {ids:?}");
        let with32: HashSet<u32> = [11, 12].into_iter().collect();
        let ids: Vec<u32> = pick_depots(&app, &HashSet::new(), &req, &with32).iter().map(|d| d.id).collect();
        assert!(ids.contains(&12), "kept the installed 32-bit depot: {ids:?}");
        // The Linux build when asked for, and its updates stay Linux.
        let linux = InstallRequest { platform: "linux".into(), ..req.clone() };
        let ids: Vec<u32> = pick_depots(&app, &HashSet::new(), &linux, &fresh).iter().map(|d| d.id).collect();
        assert_eq!(ids, vec![13]);
        let on_disk: HashSet<u32> = [13].into_iter().collect();
        assert_eq!(platform_for(&app, &req, &on_disk), "linux");
        let ids: Vec<u32> = pick_depots(&app, &HashSet::new(), &req, &on_disk).iter().map(|d| d.id).collect();
        assert_eq!(ids, vec![13]);
        assert_eq!(platform_for(&app, &req, &installed), "windows");
        assert!(has_build(&app, "linux") && has_build(&app, "windows") && !has_build(&app, "macos"));
    }

    #[test]
    fn a_language_the_player_chose_replaces_the_installed_one() {
        let d = |id, lang: &str, dlc| model::DepotInfo { id, language: lang.into(), dlc_app: dlc, manifests: vec![("public".into(), 1, 1)], ..Default::default() };
        let app = OwnedApp { app_id: 10, depots: vec![d(11, "", None), d(12, "french", None), d(13, "german", None), d(14, "french", Some(99)), d(15, "german", Some(99)), d(16, "german", Some(98))], ..Default::default() };
        let owned: HashSet<u32> = [98, 99].into();
        let old = [(11, 1), (12, 1), (14, 1)];
        let on_disk: HashSet<u32> = old.iter().map(|d| d.0).collect();
        let change = |language: &str, language_chosen| {
            let req = InstallRequest { app_id: 10, branch: "public".into(), language: language.into(), language_chosen, ..Default::default() };
            let picked: Vec<u32> = pick_depots(&app, &owned, &req, &on_disk).iter().map(|d| d.id).collect();
            let gone: Vec<u32> = dropped_depots(&app, &owned, &req, &old, &picked.iter().copied().collect()).iter().map(|d| d.0).collect();
            (picked, gone)
        };
        // The DLC that is there changes too. The other one is not fetched for that.
        assert_eq!(change("german", true), (vec![11, 13, 15], vec![12, 14]));
        // The files of English have no mark of their own in this game.
        assert_eq!(change("english", true), (vec![11], vec![12, 14]));
        // Aurora's own language is no reason to remove anything.
        assert_eq!(change("english", false), (vec![11, 12, 14], vec![]));
    }

    #[test]
    fn redistributables_are_picked_one_by_one() {
        let depot = |id| model::DepotInfo { id, os: "windows".into(), manifests: vec![("public".into(), 1, 1)], ..Default::default() };
        let app = OwnedApp { app_id: local::REDISTRIBUTABLES, depots: vec![depot(228988), depot(228989), depot(228990)], ..Default::default() };
        let pick = |asked: &[u32], installed: &[u32]| {
            let mut req = crate::tools::request(app.app_id, Path::new("."), asked.to_vec());
            crate::tools::complete(&mut req);
            pick_depots(&app, &HashSet::new(), &req, &installed.iter().copied().collect()).iter().map(|d| d.id).collect::<Vec<_>>()
        };
        assert_eq!(pick(&[228990], &[]), [228990]);
        assert_eq!(pick(&[228990], &[228988]), [228988, 228990], "the ones that are there stay");
        assert_eq!(pick(&[], &[228988]), [228988], "an update");
        assert_eq!(pick(&[], &[]), [228988, 228989, 228990], "installed from the library");
    }

    /// The official client reads these: no language, the build, the depots
    /// and the scripts of the redistributables.
    #[test]
    fn writes_the_app_manifest_of_a_tool() {
        let root = std::env::temp_dir().join(format!("sir-tool-acf-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("steamapps/common/Steamworks Shared")).unwrap();
        let app = OwnedApp {
            app_id: local::REDISTRIBUTABLES,
            name: "Steamworks Common Redistributables".into(),
            kind: "tool".into(),
            branches: vec![model::Branch { name: "public".into(), build_id: 27272748, ..Default::default() }],
            ..Default::default()
        };
        let req = crate::tools::request(app.app_id, &root, vec![228990]);
        let manifest = |depot, file: &str| depot::Manifest {
            depot,
            gid: 9,
            files: vec![depot::manifest::FileEntry { name: file.into(), install_script: true, ..Default::default() }],
            ..Default::default()
        };
        let write = |depots: &[(u32, u64, u64, Option<AppId>)], manifests: &[depot::Manifest], kept: &[(u32, u64, u64, Option<AppId>)]| {
            let scripts = install_scripts(&req, manifests, kept);
            write_app_manifest(&req, &app, "Steamworks Shared", depots, &scripts, 131, 42).unwrap();
            vdf::parse(&std::fs::read_to_string(root.join("steamapps/appmanifest_228980.acf")).unwrap()).unwrap().obj("AppState").unwrap().clone()
        };
        let first = (228988, 9, 29, None);
        write(&[first], &[manifest(228988, "_CommonRedist/vcredist/2019/installscript.vdf")], &[]);
        // One more: the script of the depot that stays is kept.
        let state = write(&[first, (228990, 9, 102, None)], &[manifest(228990, "_CommonRedist/DirectX/Jun2010/installscript.vdf")], &[first]);
        assert_eq!((state.str("StateFlags"), state.str("buildid"), state.str("LastOwner")), (Some("4"), Some("27272748"), Some("42")));
        assert_eq!(state.path(&["InstalledDepots", "228990"]).unwrap().str("manifest"), Some("9"));
        let scripts = state.obj("InstallScripts").unwrap();
        assert_eq!(scripts.str("228988"), Some(r"_CommonRedist\vcredist\2019\installscript.vdf"));
        assert_eq!(scripts.str("228990"), Some(r"_CommonRedist\DirectX\Jun2010\installscript.vdf"));
        assert!(state.obj("UserConfig").unwrap().0.is_empty(), "a tool has no language");
        assert_eq!(crate::tools::redistributables(&root).unwrap().size_on_disk, 131);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn an_empty_version_is_no_install() {
        assert!(check_size(0, true, Some(9)).unwrap_err().starts_with("Steam has no files of this version"));
        // An update may leave a game without files.
        assert_eq!(check_size(0, false, Some(9)), Ok(()));
        assert_eq!(check_size(9, true, Some(9)), Ok(()));
        assert_eq!(check_size(9, true, None), Ok(()));
        assert_eq!(check_size(5 << 20, true, Some(2 << 20)).unwrap_err(), "Not enough disk space: needs 3 MB more");
    }

    #[test]
    fn a_manifest_that_steam_wrote_stays() {
        let cache = tempfile::tempdir().unwrap();
        let path = cache.path().join("11_42.manifest");
        let of = |file: &str, created| depot::Manifest { depot: 11, gid: 42, created, files: vec![depot::manifest::FileEntry { name: file.into(), ..Default::default() }], ..Default::default() };
        let there = |before: &[u8]| {
            std::fs::write(&path, before).unwrap();
            cache_manifest(cache.path(), &of("ours", 9));
            depot::Manifest::parse(&std::fs::read(&path).unwrap()).unwrap().files[0].name.clone()
        };
        assert_eq!(there(&of("steam's", 9).to_bytes()), "steam's");
        // Incomplete, as older versions wrote them, or cut short.
        assert_eq!(there(&of("old", 0).to_bytes()), "ours");
        assert_eq!(there(&of("steam's", 9).to_bytes()[..20]), "ours");
        std::fs::remove_file(&path).unwrap();
        cache_manifest(cache.path(), &of("ours", 9));
        assert!(path.is_file());
    }

    /// The names that only Windows refuses are files like any other here, for
    /// the download, the check of the installed game, and for moving it or
    /// backing it up.
    #[cfg(not(windows))]
    #[tokio::test]
    async fn a_game_with_names_that_windows_refuses_is_whole() {
        let root = tempfile::tempdir().unwrap();
        let app = OwnedApp { app_id: 10, name: "Game".into(), ..Default::default() };
        let req = crate::tools::request(10, root.path(), vec![]);
        for folder in ["steamapps/common", "depotcache"] {
            std::fs::create_dir_all(root.path().join(folder)).unwrap();
        }
        // The SHA-1 of nothing: the files are empty.
        let sha = vec![0xda, 0x39, 0xa3, 0xee, 0x5e, 0x6b, 0x4b, 0x0d, 0x32, 0x55, 0xbf, 0xef, 0x95, 0x60, 0x18, 0x90, 0xaf, 0xd8, 0x07, 0x09];
        let files = ["lua/aux.lua", "shot 12:30.png", "plain.txt"].map(|n| depot::manifest::FileEntry { name: n.into(), sha: sha.clone(), ..Default::default() });
        let manifest = depot::Manifest { depot: 11, gid: 42, created: 9, files: files.to_vec(), ..Default::default() };
        let job = depot::DepotJob { depot: 11, manifest: manifest.clone(), key: vec![0; 32], old: None };
        depot::install(Arc::new(depot::Cdn::new(vec![])), &game_folder(&req, &app).unwrap(), vec![job], Default::default()).await.unwrap();
        cache_manifest(&root.path().join("depotcache"), &manifest);
        write_app_manifest(&req, &app, "Game", &[(11, 42, 0, None)], &vdf::Obj::default(), 0, 7).unwrap();
        let game = local::scan_library(root.path()).pop().unwrap();
        let report = local::manage::verify(root.path(), &game, &Default::default());
        assert_eq!((report.files, report.ok, report.corrupt, report.missing), (3, 3, vec![], vec![]));
        // It can also be backed up, moved and restored.
        let [moved, restored] = ["moved", "restored"].map(|name| root.path().join(name));
        std::fs::create_dir_all(&moved).unwrap();
        std::fs::create_dir_all(&restored).unwrap();
        local::manage::backup_game(&game, &root.path().join("backup"), &Default::default()).unwrap();
        local::manage::move_game(&game, &moved, &Default::default(), &|_| false).unwrap();
        local::manage::restore_game(&root.path().join("backup"), &restored, &Default::default()).unwrap();
        for library in [moved, restored] {
            assert!(["lua/aux.lua", "shot 12:30.png", "plain.txt"].iter().all(|f| library.join("steamapps/common/Game").join(f).is_file()), "{library:?}");
        }
    }

    /// An update keeps what the player chose in Steam, and leaves nothing that
    /// says that one is under way.
    #[test]
    fn an_update_keeps_the_choices_in_the_app_manifest() {
        let root = tempfile::tempdir().unwrap();
        let acf = root.path().join("steamapps/appmanifest_10.acf");
        std::fs::create_dir_all(acf.parent().unwrap()).unwrap();
        let app = OwnedApp { app_id: 10, name: "Game".into(), branches: vec![model::Branch { name: "public".into(), build_id: 222, ..Default::default() }], ..Default::default() };
        let req = crate::tools::request(10, root.path(), vec![]);
        let keys = [
            "LauncherPath", "LastPlayed", "AutoUpdateBehavior", "AllowOtherDownloadsWhileRunning", "StateFlags", "buildid", "TargetBuildID", "ScheduledAutoUpdate",
            "UpdateResult", "StagingSize", "BytesToDownload", "BytesDownloaded", "BytesToStage", "BytesStaged",
        ];
        let write = || {
            write_app_manifest(&req, &app, "Game", &[(11, 42, 100, None)], &vdf::Obj::default(), 100, 7).unwrap();
            let doc = vdf::parse(&std::fs::read_to_string(&acf).unwrap()).unwrap();
            assert_eq!(std::fs::read_dir(acf.parent().unwrap()).unwrap().count(), 1, "no temporary file is left");
            keys.map(|k| doc.obj("AppState").unwrap().str(k).unwrap_or("-").to_string())
        };
        assert_eq!(write(), ["-", "0", "0", "0", "4", "222", "222", "0", "0", "0", "0", "0", "0", "0"]);
        std::fs::write(
            &acf,
            r#""AppState" { "LauncherPath" "C:\\Steam\\steam.exe" "StateFlags" "1030" "LastPlayed" "1700000000" "StagingSize" "5" "buildid" "111" "UpdateResult" "4"
                "BytesToDownload" "9" "BytesDownloaded" "3" "BytesToStage" "8" "BytesStaged" "2" "TargetBuildID" "222" "AutoUpdateBehavior" "2"
                "AllowOtherDownloadsWhileRunning" "1" "ScheduledAutoUpdate" "1700000999" }"#,
        )
        .unwrap();
        assert_eq!(write(), [r"C:\Steam\steam.exe", "1700000000", "2", "1", "4", "222", "222", "0", "0", "0", "0", "0", "0", "0"]);
    }

    #[test]
    fn excludes_and_drops_steam_china_depots() {
        let d = |id, os: &str, lang: &str, realm: &str| model::DepotInfo {
            id,
            os: os.into(),
            language: lang.into(),
            realm: realm.into(),
            manifests: vec![("public".into(), 100 + id as u64, 1)],
            ..Default::default()
        };
        let app = OwnedApp {
            app_id: 431960,
            depots: vec![
                d(431961, "windows", "", ""),
                d(431966, "", "", "steamchina"),
                d(431967, "windows", "english", "steamchina"),
                d(431968, "windows", "", "steamglobal"),
                d(431969, "linux", "", "steamchina"),
            ],
            ..Default::default()
        };
        let req = InstallRequest {
            app_id: 431960,
            library: ".".into(),
            steam_root: ".".into(),
            branch: "public".into(),
            language: "spanish".into(),
            skip_dlc: vec![],
            add_dlc: vec![],
            platform: String::new(),
            depots: vec![],
            ..Default::default()
        };
        // Fresh install picks only global/unrestricted depots, never Steam China
        // (even through the English language fallback).
        let fresh = HashSet::new();
        let ids: Vec<u32> = pick_depots(&app, &HashSet::new(), &req, &fresh).iter().map(|d| d.id).collect();
        assert_eq!(ids, vec![431961, 431968]);
        assert!(!has_build(&app, "linux"));
        assert!(has_build(&app, "windows"));

        // Updating an install that previously downloaded 431966 drops it so its files (e.g. sc.flag) are cleaned up.
        let old = vec![(431961, 100), (431966, 200)];
        let on_disk: HashSet<u32> = old.iter().map(|(id, _)| *id).collect();
        let picked: HashSet<u32> = pick_depots(&app, &HashSet::new(), &req, &on_disk).iter().map(|d| d.id).collect();
        assert!(!picked.contains(&431966));
        assert_eq!(dropped_depots(&app, &HashSet::new(), &req, &old, &picked), vec![(431966, 200)]);
    }
}

#[cfg(test)]
mod uninstall_tests {
    use super::*;

    #[test]
    fn remove_unfinished_rejects_dotdot_and_unlinks_only_symlink() {
        let lib = std::env::temp_dir().join(format!("sir-cancel-sec-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&lib);
        let apps = lib.join("steamapps");
        let common = apps.join("common");
        let compat = apps.join("compatdata");
        std::fs::create_dir_all(&common).unwrap();
        std::fs::create_dir_all(&compat).unwrap();
        let keep = compat.join("keep.sirpart");
        std::fs::write(&keep, b"keep").unwrap();

        let req = InstallRequest {
            app_id: 1,
            library: lib.clone(),
            steam_root: lib.clone(),
            branch: "public".into(),
            language: "english".into(),
            skip_dlc: vec![],
            add_dlc: vec![],
            platform: String::new(),
            depots: vec![],
            ..Default::default()
        };

        for bad_dir in [common.join(".."), common.join("."), common.join("sub").join("..")] {
            remove_unfinished(&req, &bad_dir, true);
            remove_unfinished(&req, &bad_dir, false);
            assert!(keep.exists(), "remove_unfinished deleted outside common via {bad_dir:?}!");
            assert!(common.exists(), "remove_unfinished deleted common via {bad_dir:?}!");
        }

        #[cfg(unix)]
        {
            let outside = std::env::temp_dir().join(format!("sir-cancel-ext-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&outside);
            std::fs::create_dir_all(&outside).unwrap();
            let ext_part = outside.join("ext.sirpart");
            let ext_file = outside.join("ext.exe");
            std::fs::write(&ext_part, b"part").unwrap();
            std::fs::write(&ext_file, b"exe").unwrap();
            let sym = common.join("SymGame");
            std::os::unix::fs::symlink(&outside, &sym).unwrap();

            remove_unfinished(&req, &sym, false);
            assert!(ext_part.exists(), "remove_unfinished(fresh=false) walked into symlink!");
            assert!(ext_file.exists());

            remove_unfinished(&req, &sym, true);
            assert!(ext_part.exists(), "remove_unfinished(fresh=true) recursed into symlink target!");
            assert!(ext_file.exists(), "remove_unfinished(fresh=true) deleted symlink target!");
            assert!(std::fs::symlink_metadata(&sym).is_err(), "symlink itself was not unlinked!");
            let _ = std::fs::remove_dir_all(&outside);
        }

        let _ = std::fs::remove_dir_all(&lib);
    }
}

#[cfg(test)]
mod cancel_tests {
    use super::*;

    fn entry(name: &str, content: &[u8]) -> depot::manifest::FileEntry {
        use sha1::Digest;
        depot::manifest::FileEntry { name: name.into(), size: content.len() as u64, sha: sha1::Sha1::digest(content).to_vec(), ..Default::default() }
    }

    /// A library with the game 1 in `Game` and its record, which says that this
    /// version of depot 11 is installed, and Steam's lists of files.
    struct Lab {
        top: tempfile::TempDir,
        req: InstallRequest,
        game: PathBuf,
        record: PathBuf,
    }

    impl Lab {
        fn new() -> Self {
            let top = tempfile::tempdir().unwrap();
            let root = top.path().to_path_buf();
            let (game, record) = (root.join("steamapps/common/Game"), root.join("steamapps/appmanifest_1.acf"));
            std::fs::create_dir_all(&game).unwrap();
            std::fs::create_dir_all(root.join("depotcache")).unwrap();
            let req = InstallRequest { app_id: 1, library: root.clone(), steam_root: root, ..Default::default() };
            let lab = Self { top, req, game, record };
            lab.installed(1, "Game");
            lab
        }

        fn installed(&self, app: AppId, folder: &str) {
            let record = format!(r#""AppState" {{ "appid" "{app}" "installdir" "{folder}" "InstalledDepots" {{ "11" {{ "manifest" "1" }} }} }}"#);
            std::fs::write(self.top.path().join(format!("steamapps/appmanifest_{app}.acf")), record).unwrap();
        }

        fn version(&self, (depot, gid): Version, files: &[(&str, &str)]) {
            let files = files.iter().map(|(name, content)| entry(name, content.as_bytes())).collect();
            let m = depot::Manifest { depot, gid, created: 9, files, ..Default::default() };
            std::fs::write(self.list(depot, gid), m.to_bytes()).unwrap();
        }

        fn list(&self, depot: u32, gid: u64) -> PathBuf {
            self.top.path().join(format!("depotcache/{depot}_{gid}.manifest"))
        }

        fn files(&self, files: &[(&str, &str)]) {
            for (name, content) in files {
                let path = self.game.join(name);
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                std::fs::write(path, content).unwrap();
            }
        }

        fn note(&self, fresh: bool, versions: &[Version]) {
            Traces { fresh, versions: versions.iter().copied().collect() }.write(&self.req.library, 1);
        }

        /// Take the download off the list. Returns what is left in the folder.
        fn discard(&self) -> Vec<String> {
            discard(&self.req, &OwnedApp { app_id: 1, name: "Game".into(), install_dir: "Game".into(), ..Default::default() });
            let (mut names, mut dirs) = (Vec::new(), vec![self.game.clone()]);
            while let Some(dir) = dirs.pop() {
                for path in std::fs::read_dir(dir).into_iter().flatten().map(|e| e.unwrap().path()) {
                    if path.is_dir() { dirs.push(path) } else { names.push(path.strip_prefix(&self.game).unwrap().to_str().unwrap().replace(std::path::MAIN_SEPARATOR, "/")) }
                }
            }
            names.sort();
            names
        }
    }

    /// The note says that the folder was made for a download, but that was long ago.
    #[test]
    fn an_old_note_does_not_take_the_saves_along() {
        let lab = Lab::new();
        lab.version((11, 1), &[("game.exe", "one"), ("data/a.pak", "a"), ("settings.ini", "default")]);
        // The official client has installed the game since, and removed it. It was played.
        std::fs::remove_file(&lab.record).unwrap();
        lab.note(true, &[(11, 1)]);
        lab.files(&[("Saves/slot1.sav", "forty hours"), ("settings.ini", "mine"), ("game.exe", "one"), ("data/a.pak", "a"), ("b.pak.sirpart", "half")]);
        assert_eq!(lab.discard(), ["Saves/slot1.sav", "settings.ini"]);
        assert!(!lab.game.join("data").exists() && !local::manage::download_traces(lab.top.path(), 1).exists());

        // With a record the folder is no longer the one of a download.
        lab.note(true, &[(11, 2)]);
        assert!(Traces::read(lab.top.path(), 1).fresh);
        lab.installed(1, "Game");
        assert_eq!(Traces::read(lab.top.path(), 1), Traces { fresh: false, versions: [(11, 2)].into() });
    }

    /// Two games in one folder, as Half-Life and Counter-Strike have it.
    #[test]
    fn the_folder_of_another_game_is_left_alone() {
        let lab = Lab::new();
        lab.version((71, 1), &[("valve/pak0.pak", "both")]);
        lab.files(&[("valve/pak0.pak", "both"), ("cstrike/config.cfg", "mine"), ("valve/pak1.pak.sirpart", "half")]);
        std::fs::remove_file(&lab.record).unwrap();
        lab.installed(10, "game");
        lab.note(true, &[(71, 1)]);
        assert_eq!(lab.discard(), ["cstrike/config.cfg", "valve/pak0.pak"]);
        // Nor when the download itself had found the folder empty.
        lab.note(true, &[(71, 1)]);
        give_up(&lab.req, &lab.game, true, Traces::read(lab.top.path(), 1), &[], &|_| None);
        assert!(lab.game.join("cstrike/config.cfg").exists());
        assert_eq!(Traces::read(lab.top.path(), 1).versions, [(71, 1)].into(), "it is still known what came from the download");
    }

    #[test]
    fn a_file_of_the_player_is_not_one_of_the_new_version() {
        let lab = Lab::new();
        lab.version((11, 1), &[("game.exe", "one")]);
        lab.version((11, 2), &[("game.exe", "two"), ("dxgi.dll", "of the update"), ("settings.ini", "[a]"), ("new.pak", "new")]);
        lab.files(&[("game.exe", "one"), ("dxgi.dll", "ReShade"), ("settings.ini", "[b]"), ("new.pak", "new")]);
        lab.note(false, &[(11, 2)]);
        assert_eq!(lab.discard(), ["dxgi.dll", "game.exe", "settings.ini"]);
    }

    #[test]
    fn cancel_removes_only_unfinished_files() {
        let lib = std::env::temp_dir().join(format!("sir-cancel-{}", std::process::id()));
        let game = lib.join("steamapps").join("common").join("Game");
        std::fs::create_dir_all(game.join("data")).unwrap();
        std::fs::write(game.join("game.exe"), b"done").unwrap();
        std::fs::write(game.join("data").join("big.pak.sirpart"), b"half").unwrap();
        let req = InstallRequest { app_id: 1, library: lib.clone(), steam_root: lib.clone(), branch: "public".into(), language: "english".into(), skip_dlc: vec![], add_dlc: vec![], platform: String::new(), depots: vec![], ..Default::default() };
        // An update: the finished file stays, the unfinished one goes.
        remove_unfinished(&req, &game, false);
        assert!(game.join("game.exe").exists());
        assert!(!game.join("data").join("big.pak.sirpart").exists());
        // The official client has begun with this game since: its files stay.
        let record = lib.join("steamapps/appmanifest_1.acf");
        std::fs::write(&record, "").unwrap();
        std::fs::write(game.join("more.pak.sirpart"), b"half").unwrap();
        let list = |(depot, gid): Version| Some(depot::Manifest { depot, gid, files: if depot == 7 { vec![entry("game.exe", b"done")] } else { vec![] }, ..Default::default() });
        let traces = |fresh| Traces { fresh, versions: [(7, 1)].into() };
        for fresh in [true, false] {
            give_up(&req, &game, fresh, traces(fresh), &[], &list);
            assert!(game.join("game.exe").exists() && !game.join("more.pak.sirpart").exists());
        }
        // What an update was adding goes.
        give_up(&req, &game, false, traces(false), &[(8, 1)], &list);
        assert!(game.exists() && !game.join("game.exe").exists());
        std::fs::remove_file(&record).unwrap();
        // A new install: the whole folder goes.
        give_up(&req, &game, true, traces(true), &[], &list);
        assert!(!game.exists());
        // Never outside steamapps/common.
        let other = lib.join("elsewhere");
        std::fs::create_dir_all(&other).unwrap();
        remove_unfinished(&req, &other, true);
        assert!(other.exists());
        let _ = std::fs::remove_dir_all(lib);
    }

    #[test]
    fn dropped_and_added_cleanup_rejects_traversal() {
        let root = std::env::temp_dir().join(format!("sir-dl-aur02-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let game = root.join("steamapps").join("common").join("Game");
        let cache = root.join("depotcache");
        std::fs::create_dir_all(&game).unwrap();
        std::fs::create_dir_all(&cache).unwrap();
        let victim = root.join("steamapps").join("common").join("victim.txt");
        std::fs::write(&victim, b"precious").unwrap();
        std::fs::write(game.join("dlc.pak"), b"dlc").unwrap();

        let bad_manifest = depot::Manifest {
            depot: 77,
            gid: 1,
            files: vec![
                entry("../victim.txt", b"precious"),
                entry("dlc.pak", b"dlc"),
            ],
            ..Default::default()
        };
        std::fs::write(cache.join("77_1.manifest"), bad_manifest.to_bytes()).unwrap();
        let req = InstallRequest {
            app_id: 1,
            library: root.clone(),
            steam_root: root.clone(),
            branch: "public".into(),
            language: "english".into(),
            skip_dlc: vec![],
            add_dlc: vec![],
            platform: String::new(),
            depots: vec![],
            ..Default::default()
        };
        remove_dropped(&req, &game, &[(77, 1)], &[]);
        assert!(victim.exists(), "remove_dropped deleted outside install dir!");
        assert!(!game.join("dlc.pak").exists());

        std::fs::write(game.join("dlc.pak"), b"dlc").unwrap();
        given_up::clear(&req, &game, [(77, 1)], &[], &|v| cached(&cache, v));
        assert!(victim.exists(), "a given up version deleted outside install dir!");
        assert!(!game.join("dlc.pak").exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    /// An update to another version that was adding a DLC is taken out of the queue.
    #[test]
    fn a_download_that_is_given_up_leaves_the_game_as_it_was() {
        let lab = Lab::new();
        let root = lab.top.path();
        lab.version((11, 1), &[("game.exe", "1"), ("Data\\a.pak", "a")]);
        lab.version((11, 2), &[("game.exe", "2"), ("data/a.pak", "a"), ("beta.pak", "b")]);
        lab.version((71, 1), &[("dlc.pak", "d"), ("steam_api64.dll", "s")]);
        lab.files(&[("game.exe", "1"), ("beta.pak", "b"), ("dlc.pak", "d"), ("mod.txt", "m"), ("big.pak.sirpart", "h")]);
        lab.note(false, &[(11, 1), (11, 2), (71, 1)]);
        assert_eq!(lab.discard(), ["game.exe", "mod.txt"]);
        // The program may be the one of the beta: a later download looks into it.
        let left = Traces::read(root, 1);
        assert_eq!(left, Traces { fresh: false, versions: [(11, 2)].into() });
        let list = |(depot, gid): Version| cached(&root.join("depotcache"), (depot, gid));
        let wanted = list((11, 1)).unwrap();
        assert_eq!(given_up::suspects(left.versions, &[wanted], &list), Some(["game.exe".to_string()].into()));

        // Without the list of the installed version nobody knows which files it has too.
        std::fs::remove_file(lab.list(11, 1)).unwrap();
        lab.files(&[("beta.pak", "b"), ("dlc.pak", "d"), ("steam_api64.dll", "s"), ("big.pak.sirpart", "h")]);
        lab.note(false, &[(11, 2), (71, 1)]);
        let all = ["beta.pak", "dlc.pak", "game.exe", "mod.txt", "steam_api64.dll"];
        assert_eq!((lab.discard(), Traces::read(root, 1).versions), (all.map(String::from).to_vec(), [(11, 2), (71, 1)].into()));

        // No record says what is installed: files that the player had copied there stay.
        std::fs::remove_file(&lab.record).unwrap();
        assert_eq!(lab.discard(), all);

        // A new install, which failed in an earlier run of Aurora.
        std::fs::remove_file(lab.game.join("mod.txt")).unwrap();
        lab.files(&[("game.exe", "2")]);
        lab.note(true, &[(11, 2), (71, 1)]);
        assert!(lab.discard().is_empty());
        assert!(!lab.game.exists() && !local::manage::download_traces(root, 1).exists());
        assert!(vacant(&lab.game));
        std::fs::create_dir(&lab.game).unwrap();
        assert!(vacant(&lab.game));
        lab.files(&[("mod.txt", "m")]);
        assert!(!vacant(&lab.game));
    }

    #[cfg(unix)]
    #[test]
    fn a_dropped_depot_takes_its_links_along() {
        let root = std::env::temp_dir().join(format!("sir-drop-links-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let game = root.join("steamapps/common/Game");
        std::fs::create_dir_all(&game).unwrap();
        std::fs::create_dir_all(root.join("depotcache")).unwrap();
        let file = |name: &str, link: Option<&str>| depot::manifest::FileEntry {
            name: name.into(), link: link.map(Into::into), ..Default::default()
        };
        let dlc = depot::Manifest { depot: 77, gid: 1, files: vec![file("libdlc.so.1.2", None), file("libdlc.so", Some("libdlc.so.1.2"))], ..Default::default() };
        std::fs::write(root.join("depotcache/77_1.manifest"), dlc.to_bytes()).unwrap();
        std::fs::write(game.join("libdlc.so.1.2"), b"").unwrap();
        std::os::unix::fs::symlink("libdlc.so.1.2", game.join("libdlc.so")).unwrap();
        remove_dropped(&crate::tools::request(1, &root, vec![]), &game, &[(77, 1)], &[]);
        assert_eq!(std::fs::read_dir(&game).unwrap().count(), 0);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn validates_install_folder_name() {
        let mk = |install_dir: &str, name: &str| OwnedApp {
            app_id: 1,
            install_dir: install_dir.into(),
            name: name.into(),
            ..Default::default()
        };
        for bad in ["..", ".", "../outside", "a/b", r"a\b", "/etc", r"C:\Windows", "game.sirpart"] {
            assert!(install_folder_name(&mk(bad, "Good")).is_err(), "accepted {bad:?}");
        }
        // Only Windows can't have a folder of this name.
        assert_eq!(install_folder_name(&mk("CON", "Good")).is_err(), cfg!(windows));
        assert!(install_folder_name(&mk("", "..")).is_err());
        assert!(install_folder_name(&mk("", "../outside")).is_err());
        assert_eq!(install_folder_name(&mk("", "NUL")).is_err(), cfg!(windows));
        assert_eq!(install_folder_name(&mk("Half-Life 2", "HL2")).unwrap(), "Half-Life 2");
        assert_eq!(install_folder_name(&mk("", "Half-Life: Source")).unwrap(), "Half-Life_ Source");
    }
}

#[cfg(test)]
mod found_files_tests {
    use super::*;

    #[test]
    fn a_game_goes_where_its_files_are() {
        let top = std::env::temp_dir().join(format!("sir-found-{}", std::process::id()));
        let libraries = ["one", "two", "three"].map(|l| top.join(l));
        let app = OwnedApp { app_id: 1, name: "The Game".into(), install_dir: "Game".into(), ..Default::default() };
        let folder = |l: &Path| l.join("steamapps").join("common").join("Game");
        assert_eq!(library_with_files(&app, &libraries), None, "no library is there");
        std::fs::create_dir_all(folder(&libraries[0])).unwrap();
        for l in &libraries[1..] {
            std::fs::create_dir_all(folder(l)).unwrap();
            std::fs::write(folder(l).join("game.pak"), "x").unwrap();
        }
        assert_eq!(library_with_files(&app, &libraries), Some(&libraries[1]), "an empty folder says nothing");
        assert_eq!(library_with_files(&app, libraries.iter().rev()), Some(&libraries[2]));
        assert_eq!(library_with_files(&OwnedApp { install_dir: "../two".into(), ..app }, &libraries), None);
        let _ = std::fs::remove_dir_all(&top);
    }
}

#[cfg(test)]
mod update_hours_tests {
    use super::*;

    #[test]
    fn the_hours_can_go_past_midnight() {
        let open = |hours| (0..24).filter(|h| in_hours(hours, *h)).collect::<Vec<u8>>();
        assert_eq!(open(Some((1, 7))), [1, 2, 3, 4, 5, 6]);
        assert_eq!(open(Some((22, 2))), [0, 1, 22, 23]);
        assert_eq!(open(Some((5, 5))).len(), 24);
        assert_eq!(open(None).len(), 24);
    }

    #[test]
    fn a_queue_of_an_older_version_does_not_say_who_asked() {
        let mut old = serde_json::to_value(InstallRequest { auto: true, ..Default::default() }).unwrap();
        old.as_object_mut().unwrap().remove("auto");
        assert!(!serde_json::from_value::<InstallRequest>(old).unwrap().auto);
    }
}
