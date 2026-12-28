//! Downloading subscribed Workshop items, the way Steam does: into
//! `<library>/steamapps/workshop/content/<app>/<item>`, recorded in
//! `steamapps/workshop/appworkshop_<app>.acf`. Games find them there through
//! ISteamUGC (our steamclient DLL reads the same folder).
//!
//! Most items are depot content: the item's `hcontent_file` is a manifest in
//! the game's own depot (depot id = app id), fetched and installed like a
//! game. Old ("legacy") items are a single file at `file_url`. Their
//! `hcontent_file` is that file's handle, not a manifest. The file is stored as
//! `<handle>_legacy.bin`, and the record has the handle as `ugchandle`, both as
//! Steam does. Games are given the file itself for those (see the steamclient's
//! `GetItemInstallInfo`).

use model::{AppId, SteamId};
use net::Connection;
use proto::*;
use sha1::{Digest, Sha1};
use std::collections::{BTreeMap, HashSet};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// For a legacy item whose size Steam doesn't say. The others may be as large
/// as Steam says.
const MAX_LEGACY_ITEM_BYTES: u64 = 512 * 1024 * 1024;
/// What Steam writes as the manifest of a legacy item.
const NO_MANIFEST: &str = "-1";
/// The end of the name of a file that isn't complete.
const PART: &str = ".sirpart";

/// Download settings for a Workshop sync.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncOptions {
    pub concurrency: u32,
    pub limit_kbps: u64,
    pub preferred_host: Option<String>,
}

impl Default for SyncOptions {
    fn default() -> Self {
        Self { concurrency: 16, limit_kbps: 0, preferred_host: None }
    }
}

/// What a sync did.
#[derive(Debug, Clone, Default)]
pub struct Report {
    /// Items downloaded or updated: (id, title).
    pub downloaded: Vec<(u64, String)>,
    /// Items that failed: (id, title, why).
    pub failed: Vec<(u64, String, String)>,
}

/// The library folder (the one with `steamapps`) for a game's install folder
/// `<library>/steamapps/common/<dir>`.
pub fn library_of(install_dir: &Path) -> Option<PathBuf> {
    let common = install_dir.parent()?;
    let steamapps = common.parent()?;
    let named = |p: &Path, n: &str| p.file_name().is_some_and(|f| f.to_string_lossy().eq_ignore_ascii_case(n));
    (named(common, "common") && named(steamapps, "steamapps")).then(|| steamapps.parent().map(Path::to_path_buf)).flatten()
}

/// An item that the account subscribes to, for the page of its game.
#[derive(Debug, Clone, Default)]
pub struct Subscribed {
    pub entry: crate::hub::FileEntry,
    /// When the account subscribed, in Unix seconds. 0 when Steam doesn't say.
    pub since: u32,
    /// The items that it needs, whether the account has them or not.
    pub needs: Vec<u64>,
    /// The game looks after it by itself, and Steam doesn't show it in its list.
    pub by_game: bool,
}

/// What [`crate::Command::WorkshopChange`] does.
#[derive(Debug, Clone, PartialEq)]
pub enum Change {
    /// Unsubscribe from these items.
    Leave(Vec<u64>),
    /// Subscribe to all items of a collection. `only`: every other subscription
    /// of the game goes. `count`: how many items it has, for the message when
    /// Steam refuses.
    Collection { id: u64, count: usize, only: bool },
}

/// Every item this account subscribes to for `app` with the time it did (0 when
/// Steam doesn't say), the newest first.
pub async fn subscribed(conn: &Connection, me: SteamId, app: AppId) -> Result<Vec<(u64, u32)>, String> {
    let mut ids = Vec::new();
    // shortcut: 20,000 items at most, so that a wrong total can't ask for ever.
    for page in 1..=200 {
        let req = CPublishedFileGetUserFilesRequest {
            steamid: Some(me),
            appid: Some(app),
            page: Some(page),
            numperpage: Some(100),
            r#type: Some("mysubscriptions".into()),
            sortmethod: Some("subscriptiondate".into()),
            ids_only: Some(true),
            return_vote_data: Some(false),
            ..Default::default()
        };
        let r: CPublishedFileGetUserFilesResponse = conn.call("PublishedFile.GetUserFiles#1", &req).await.map_err(|e| e.to_string())?;
        let got = r.publishedfiledetails.len();
        ids.extend(r.publishedfiledetails.iter().map(|d| (d.publishedfileid(), d.time_subscribed())));
        if got < 100 || ids.len() as u32 >= r.total() {
            break;
        }
    }
    Ok(ids)
}

/// Subscribe to a collection: [`Change::Collection`]. Steam does it in one step,
/// so a connection that breaks can't leave half of it. Returns the items that
/// came and those that went.
pub async fn take_collection(conn: &Connection, me: SteamId, app: AppId, id: u64, only: bool) -> Result<(Vec<u64>, Vec<u64>), String> {
    let before = subscribed(conn, me, app).await?;
    let req = CPublishedFileSetSubscriptionListFromCollectionRequest { appid: Some(app), list_type: Some(1), publishedfileid: Some(id), add_only: Some(!only) };
    let _: CPublishedFileSetSubscriptionListFromCollectionResponse = conn.call("PublishedFile.SetSubscriptionListFromCollection#1", &req).await.map_err(|e| e.to_string())?;
    // It is done. Without this answer nobody knows what changed, and no files are deleted.
    let after = subscribed(conn, me, app).await.unwrap_or_else(|_| before.clone());
    let new = |from: &[(u64, u32)], to: &[(u64, u32)]| {
        let from: HashSet<u64> = from.iter().map(|n| n.0).collect();
        to.iter().map(|n| n.0).filter(|id| !from.contains(id)).collect()
    };
    Ok((new(&before, &after), new(&after, &before)))
}

/// What Steam says of these items, a hundred in each question.
async fn details(conn: &Connection, ids: &[u64], language: i32) -> Result<Vec<PublishedFileDetails>, String> {
    let mut all = Vec::new();
    for ids in ids.chunks(100) {
        let req = CPublishedFileGetDetailsRequest {
            publishedfileids: ids.to_vec(),
            includechildren: Some(true),
            includetags: Some(true),
            short_description: Some(true),
            strip_description_bbcode: Some(true),
            language: Some(language),
            ..Default::default()
        };
        let r: CPublishedFileGetDetailsResponse = conn.call("PublishedFile.GetDetails#1", &req).await.map_err(|e| e.to_string())?;
        all.extend(r.publishedfiledetails);
    }
    Ok(all)
}

/// The subscriptions of the account for `app`, the newest first, in words of `language`.
pub async fn list(conn: &Connection, me: SteamId, app: AppId, language: &str) -> Result<Vec<Subscribed>, String> {
    let now = subscribed(conn, me, app).await?;
    let ids: Vec<u64> = now.iter().map(|n| n.0).collect();
    let mut known: BTreeMap<u64, PublishedFileDetails> = details(conn, &ids, crate::hub::language_id(language)).await?.into_iter().map(|d| (d.publishedfileid(), d)).collect();
    Ok(now.into_iter().map(|(id, since)| listed(id, since, &known.remove(&id).unwrap_or_default())).collect())
}

fn listed(id: u64, since: u32, d: &PublishedFileDetails) -> Subscribed {
    /// k_EWorkshopFileTypeGameManagedItem
    const GAME_MANAGED: u32 = 15;
    // Steam may no longer say anything about an item that was taken away. The account still has it.
    let entry = if d.result() == 1 { crate::hub::entry(d) } else { Default::default() };
    Subscribed {
        entry: crate::hub::FileEntry { id, ..entry },
        since: if since > 0 { since } else { d.time_subscribed() },
        needs: d.children.iter().map(|c| c.publishedfileid()).collect(),
        by_game: d.file_type() == GAME_MANAGED,
    }
}

/// One change at a time to a game's items in a library: each one reads the
/// record, works for a while and writes all of it again.
fn turn(library: &Path, app: AppId) -> Arc<tokio::sync::Mutex<()>> {
    static TURNS: std::sync::Mutex<BTreeMap<(PathBuf, AppId), Arc<tokio::sync::Mutex<()>>>> = std::sync::Mutex::new(BTreeMap::new());
    TURNS.lock().unwrap().entry((library.to_path_buf(), app)).or_default().clone()
}

/// Delete the files of these items, and take them out of the record.
pub async fn remove(app: AppId, library: &Path, items: Vec<u64>) {
    let _turn = turn(library, app).lock_owned().await;
    let ws = library.join("steamapps").join("workshop");
    let _ = tokio::task::spawn_blocking(move || {
        let mut record = Record::load(&ws, app);
        let before = record.installed.len();
        for id in items {
            let item = local::manage::WorkshopItem { id, size: 0, updated: 0, folder: ws.join("content").join(app.to_string()).join(id.to_string()) };
            match local::manage::delete_workshop_files(&item) {
                Ok(()) => drop(record.installed.remove(&id)),
                Err(e) => tracing::warn!("workshop {app}/{id} not deleted: {e}"),
            }
        }
        if record.installed.len() < before
            && let Err(e) = record.save(&ws, app)
        {
            tracing::warn!("workshop record of {app}: {e}");
        }
    })
    .await;
}

/// Download (or update) `items`, or every subscribed item when `items` is
/// empty. Items already installed at the current version are skipped.
pub async fn sync(
    conn: &Connection,
    me: SteamId,
    app: AppId,
    library: &Path,
    cell_id: u32,
    items: Vec<u64>,
    options: SyncOptions,
) -> Result<Report, String> {
    let ids = if items.is_empty() { subscribed(conn, me, app).await?.into_iter().map(|n| n.0).collect() } else { items };
    let mut report = Report::default();
    if ids.is_empty() {
        return Ok(report);
    }
    let details = details(conn, &ids, 0).await?;
    let ws = library.join("steamapps").join("workshop");
    let _turn = turn(library, app).lock_owned().await;
    let mut record = Record::load(&ws, app);
    let mut cdn: Option<Arc<depot::Cdn>> = None;
    for d in details.iter().filter(|d| d.result() == 1) {
        let id = d.publishedfileid();
        let title = d.title().to_string();
        let manifest = d.hcontent_file();
        let dir = match depot::install::resolve_inside(&ws, &format!("content/{app}/{id}")) {
            Ok(p) => p,
            Err(e) => {
                report.failed.push((id, title, e.to_string()));
                continue;
            }
        };
        // A file link means a legacy item, whatever `hcontent_file` holds.
        let legacy = !d.file_url().is_empty();
        if record.installed.get(&id).is_some_and(|i| i.is_current(&dir, manifest, legacy, d.time_updated())) {
            continue;
        }
        let result = if legacy {
            let sha = ugc_file_sha(conn, app, manifest).await;
            legacy_item(d.file_url(), d.file_size(), &sha, &dir, &legacy_file_name(manifest), options.limit_kbps).await
        } else if manifest != 0 {
            if cdn.is_none() {
                let mut c = depot::Cdn::new(crate::download::content_servers(conn, cell_id).await?);
                if let Some(host) = &options.preferred_host {
                    c = c.prefer(host);
                }
                let c = Arc::new(c.find_cache().await);
                if c.server_count() == 0 {
                    report.failed.push((id, title, "Steam returned no HTTPS content servers".into()));
                    continue;
                }
                c.rank().await;
                cdn = Some(c);
            }
            depot_item(conn, cdn.clone().unwrap(), app, manifest, &dir, options.concurrency, options.limit_kbps).await
        } else {
            Err("Steam has no files for this item".into())
        };
        match result {
            Ok(size) => {
                tracing::info!("workshop {app}/{id} ({title}): {size} bytes");
                record.installed.insert(id, Installed { size, updated: d.time_updated(), manifest, subscribed_by: me, legacy });
                // Saved after each item, so an interrupted sync keeps what's done.
                record.save(&ws, app).map_err(|e| e.to_string())?;
                report.downloaded.push((id, title));
            }
            Err(e) => {
                tracing::warn!("workshop {app}/{id}: {e}");
                report.failed.push((id, title, e));
            }
        }
    }
    Ok(report)
}

/// A game waits for its items, and nobody can pause or cancel this download, so
/// a network cut ends it. `depot::install` goes on from there the next time.
fn workshop_progress(concurrency: u32, limit_kbps: u64) -> Arc<depot::Progress> {
    let progress = Arc::new(depot::Progress::default());
    let concurrency = if concurrency == 0 { 16 } else { concurrency.clamp(1, 64) };
    progress.concurrency.store(concurrency, std::sync::atomic::Ordering::Relaxed);
    progress.limit_kbps.store(limit_kbps, std::sync::atomic::Ordering::Relaxed);
    progress.waited_for.store(true, std::sync::atomic::Ordering::Relaxed);
    progress
}

/// An item stored as a manifest in the game's depot (depot id = app id).
async fn depot_item(
    conn: &Connection,
    cdn: Arc<depot::Cdn>,
    app: AppId,
    gid: u64,
    dir: &Path,
    concurrency: u32,
    limit_kbps: u64,
) -> Result<u64, String> {
    let key = crate::download::depot_key(conn, app, app).await.map_err(|e| e.to_string())?;
    let code = crate::download::request_code(conn, app, app, gid, "public").await.unwrap_or(0);
    let raw = cdn.manifest(app, gid, code).await.map_err(|e| e.to_string())?;
    let mut manifest = depot::Manifest::from_cdn(&raw).map_err(|e| e.to_string())?;
    manifest.decrypt_names(&key).map_err(|e| e.to_string())?;
    let size = manifest.original_size;
    depot::install::ensure_real_dir(dir).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let job = depot::DepotJob { depot: app, manifest, key, old: None };
    depot::install(cdn, dir, vec![job], workshop_progress(concurrency, limit_kbps)).await.map_err(|e| e.to_string())?;
    Ok(size)
}

/// The SHA-1 of a legacy item's file, as Steam Cloud has it. Empty when Steam
/// doesn't say: the file is then taken without a check.
async fn ugc_file_sha(conn: &Connection, app: AppId, ugcid: u64) -> String {
    if ugcid == 0 {
        return String::new();
    }
    let req = CCloudGetFileDetailsRequest { ugcid: Some(ugcid), appid: Some(app) };
    match conn.call::<_, CCloudGetFileDetailsResponse>("Cloud.GetFileDetails#1", &req).await {
        Ok(r) => r.details.and_then(|d| d.file_sha).unwrap_or_default(),
        Err(e) => {
            tracing::warn!("no checksum for Workshop file {ugcid}: {e}");
            String::new()
        }
    }
}

fn legacy_http() -> &'static reqwest::Client {
    static HTTP: std::sync::OnceLock<reqwest::Client> = std::sync::OnceLock::new();
    HTTP.get_or_init(|| {
        reqwest::Client::builder()
            // None for the whole file: how long it takes depends on its size.
            .connect_timeout(Duration::from_secs(5))
            .read_timeout(Duration::from_secs(15))
            .https_only(true)
            .redirect(reqwest::redirect::Policy::custom(|attempt| {
                if attempt.previous().len() >= 5 {
                    attempt.error("too many redirects")
                } else if attempt.url().scheme() != "https" {
                    attempt.error("refusing non-HTTPS redirect")
                } else {
                    attempt.follow()
                }
            }))
            .build()
            .unwrap_or_default()
    })
}

fn validate_https_url(url: &str) -> Result<reqwest::Url, String> {
    if url.is_empty() || url.contains('\\') || url.chars().any(|c| c.is_control()) {
        return Err("invalid Workshop item URL".into());
    }
    let mut parsed = reqwest::Url::parse(url).map_err(|e| format!("invalid Workshop item URL: {e}"))?;
    // Some older items have an http address. Their file only comes over HTTPS.
    if parsed.scheme() == "http" {
        parsed.set_scheme("https").map_err(|()| "invalid Workshop item URL")?;
    }
    if parsed.scheme() != "https" {
        return Err("refusing non-HTTPS Workshop item URL".into());
    }
    if !parsed.username().is_empty() || parsed.password().is_some() || parsed.host_str().is_none_or(|h| h.is_empty()) {
        return Err("invalid Workshop item URL authority".into());
    }
    Ok(parsed)
}

fn is_symlink_or_reparse(meta: &std::fs::Metadata) -> bool {
    if meta.file_type().is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
        if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return true;
        }
    }
    false
}

fn legacy_file_name(handle: u64) -> String {
    format!("{handle}_legacy.bin")
}

fn decode_hex_sha1(hex_str: &str) -> Option<[u8; 20]> {
    if hex_str.len() != 40 || !hex_str.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let mut out = [0u8; 20];
    for (i, slot) in out.iter_mut().enumerate() {
        *slot = u8::from_str_radix(&hex_str[i * 2..i * 2 + 2], 16).ok()?;
    }
    Some(out)
}

fn parse_expected_sha1(file_sha: &[u8]) -> Result<Option<[u8; 20]>, String> {
    if file_sha.is_empty() {
        return Ok(None);
    }
    if file_sha.len() == 20 {
        let mut out = [0u8; 20];
        out.copy_from_slice(file_sha);
        return Ok(Some(out));
    }
    let text = std::str::from_utf8(file_sha).map_err(|_| "invalid Workshop SHA-1 checksum".to_string())?.trim();
    if text.is_empty() {
        return Ok(None);
    }
    decode_hex_sha1(text).map(Some).ok_or_else(|| "invalid Workshop SHA-1 checksum".into())
}

/// An old-style item: one file on Steam's UGC servers. `size` is what Steam
/// says it has, 0 when it doesn't.
async fn legacy_item(url: &str, size: u64, file_sha: &str, dir: &Path, name: &str, limit_kbps: u64) -> Result<u64, String> {
    let parsed_url = validate_https_url(url)?;
    let sha = parse_expected_sha1(file_sha.as_bytes())?;
    let resp = legacy_http()
        .get(parsed_url)
        .send()
        .await
        .and_then(|r| r.error_for_status())
        .map_err(|e| e.to_string())?;
    if resp.url().scheme() != "https" {
        return Err("refusing non-HTTPS Workshop redirect".into());
    }
    save_legacy(resp, size, sha, dir, name, limit_kbps).await
}

/// Write the file of a legacy item. It gets its name once all of it is there.
async fn save_legacy(mut resp: reqwest::Response, size: u64, sha: Option<[u8; 20]>, dir: &Path, name: &str, limit_kbps: u64) -> Result<u64, String> {
    let max = if size == 0 { MAX_LEGACY_ITEM_BYTES } else { size };
    let too_big = || format!("Workshop item is larger than {max} bytes");
    if resp.content_length().is_some_and(|len| len > max) {
        return Err(too_big());
    }
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let dir_meta = std::fs::symlink_metadata(dir).map_err(|e| e.to_string())?;
    if is_symlink_or_reparse(&dir_meta) || !dir_meta.is_dir() {
        return Err("refusing symlink Workshop directory".into());
    }
    let mut part = tempfile::Builder::new();
    part.prefix(name).suffix(PART);
    // As any other file: a temporary one is for its owner only.
    #[cfg(unix)]
    part.permissions(<std::fs::Permissions as std::os::unix::fs::PermissionsExt>::from_mode(0o666));
    let mut part = part.tempfile_in(dir).map_err(|e| e.to_string())?;
    let progress = workshop_progress(1, limit_kbps);
    let (started, mut hash, mut got) = (Instant::now(), Sha1::new(), 0);
    while let Some(chunk) = resp.chunk().await.map_err(|e| e.to_string())? {
        got += chunk.len() as u64;
        if got > max {
            return Err(too_big());
        }
        hash.update(&chunk);
        part.write_all(&chunk).map_err(|e| e.to_string())?;
        depot::install::throttle(&progress, got, started).await;
    }
    if sha.is_some_and(|sha| hash.finalize()[..] != sha) {
        return Err("Workshop item failed SHA-1 checksum verification".into());
    }
    part.persist(dir.join(name)).map_err(|e| e.to_string())?;
    remove_older(dir, name);
    Ok(got)
}

/// Remove the file of an older version of a legacy item, and what is left of a
/// download that was interrupted.
fn remove_older(dir: &Path, keep: &str) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = e.file_name();
        let name = name.to_string_lossy();
        // `file_type` doesn't follow a link.
        if name != keep && (name.ends_with("_legacy.bin") || name.ends_with(PART)) && e.file_type().is_ok_and(|t| t.is_file()) {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

#[cfg(test)]
mod legacy_tests {
    use super::*;

    #[test]
    fn legacy_item_never_asks_in_clear_text() {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        rt.block_on(async {
            let (addr, first) = crate::cloud::first_bytes_sent().await;

            let dir = std::env::temp_dir().join(format!("sir-ws-http-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            let url = format!("http://{addr}/item.bin");
            let res = legacy_item(&url, 0, "", &dir, "1_legacy.bin", 0).await;
            let first = first.await.unwrap();
            let _ = std::fs::remove_dir_all(&dir);

            assert!(res.is_err(), "a server without TLS gave an item");
            assert_eq!(first.first(), Some(&0x16), "not a TLS handshake: {first:?}");
        });
    }

    #[test]
    fn legacy_url_and_checksum() {
        assert!(validate_https_url("https://steamuserimages-a.akamaihd.net/ugc/123/mod.zip").is_ok());
        assert_eq!(validate_https_url("http://steamuserimages-a.akamaihd.net/ugc/123/mod.zip").unwrap().as_str(), "https://steamuserimages-a.akamaihd.net/ugc/123/mod.zip");
        assert!(validate_https_url("file:///etc/passwd").is_err());
        assert!(validate_https_url("https://user:pass@example.com/mod.zip").is_err());

        let digest = [0xab; 20];
        assert_eq!(parse_expected_sha1(b""), Ok(None));
        assert_eq!(parse_expected_sha1(&digest), Ok(Some(digest)));
        assert_eq!(parse_expected_sha1("AB".repeat(20).as_bytes()), Ok(Some(digest)));
        assert_eq!(parse_expected_sha1("ab".repeat(20).as_bytes()), Ok(Some(digest)));
        assert!(parse_expected_sha1(b"not-a-valid-sha1").is_err());
    }

    /// The answer of a server that sends exactly these bytes.
    async fn answer(sent: Vec<u8>) -> reqwest::Response {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/", listener.local_addr().unwrap());
        tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let _ = socket.read(&mut [0; 1024]).await;
            let _ = socket.write_all(&sent).await;
        });
        reqwest::Client::builder().no_proxy().build().unwrap().get(url).send().await.unwrap()
    }

    #[tokio::test]
    async fn a_legacy_item_is_written_as_steam_does_or_not_at_all() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("42");
        std::fs::create_dir_all(dir.join("sub_legacy.bin")).unwrap();
        for old in ["1_legacy.bin", "2_legacy.binXy.sirpart", "readme.txt"] {
            std::fs::write(dir.join(old), b"old").unwrap();
        }
        let left = || {
            let mut left: Vec<_> = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.file_name().into_string().unwrap()).collect();
            left.sort();
            left
        };
        let before = left();
        let body = vec![7u8; 100_000];
        let sha: [u8; 20] = Sha1::digest(&body).into();
        let with_length = |n: usize| [format!("HTTP/1.1 200 OK\r\nContent-Length: {n}\r\n\r\n").as_bytes(), &body].concat();
        let no_length = [b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n", body.as_slice()].concat();
        let save = async |sent: Vec<u8>, size, sha| save_legacy(answer(sent).await, size, Some(sha), &dir, "3_legacy.bin", 400).await;

        // Longer than Steam says, broken off, and with other bytes.
        assert!(save(with_length(100_000), 99_999, sha).await.is_err());
        assert!(save(no_length.clone(), 99_999, sha).await.is_err());
        assert!(save(with_length(100_001), 0, sha).await.is_err());
        assert!(save(with_length(100_000), 100_000, [0; 20]).await.is_err());
        assert_eq!(left(), before);

        let begun = Instant::now();
        assert_eq!(save(no_length, 100_000, sha).await, Ok(100_000));
        assert!(begun.elapsed() >= Duration::from_millis(240), "400 KB/s: {:?}", begun.elapsed());
        assert_eq!(left(), ["3_legacy.bin", "readme.txt", "sub_legacy.bin"]);
        assert!(std::fs::read(dir.join("3_legacy.bin")).unwrap() == body);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = |name: &str| std::fs::metadata(dir.join(name)).unwrap().permissions().mode();
            assert_eq!(mode("3_legacy.bin"), mode("readme.txt"));
        }
    }
}

struct Installed {
    size: u64,
    updated: u32,
    /// The item's `hcontent_file`: for a legacy item the handle of its file.
    manifest: u64,
    subscribed_by: SteamId,
    /// A single file (see the module notes).
    legacy: bool,
}

impl Installed {
    /// Is it what Steam has now, and still in the item's folder?
    fn is_current(&self, dir: &Path, manifest: u64, legacy: bool, updated: u32) -> bool {
        (self.manifest, self.legacy) == (manifest, legacy)
            && self.updated >= updated
            && if legacy { dir.join(legacy_file_name(manifest)).is_file() } else { dir.is_dir() }
    }
}

/// `appworkshop_<app>.acf`, the record Steam keeps of installed items.
struct Record {
    installed: BTreeMap<u64, Installed>,
}

impl Record {
    fn load(ws: &Path, app: AppId) -> Record {
        let mut installed = BTreeMap::new();
        let text = std::fs::read_to_string(ws.join(format!("appworkshop_{app}.acf"))).unwrap_or_default();
        if let Ok(doc) = vdf::parse(&text) {
            let details = doc.path(&["AppWorkshop", "WorkshopItemDetails"]);
            if let Some(items) = doc.path(&["AppWorkshop", "WorkshopItemsInstalled"]) {
                for (id, v) in items.iter() {
                    let (Ok(id), Some(o)) = (id.parse::<u64>(), v.as_obj()) else { continue };
                    let detail = details.and_then(|d| d.obj(&id.to_string()));
                    let by = detail.and_then(|d| d.u64("subscribedby")).unwrap_or(0);
                    let handle = o.u64("ugchandle");
                    installed.insert(
                        id,
                        Installed {
                            size: o.u64("size").unwrap_or(0),
                            updated: o.u64("timeupdated").unwrap_or(0) as u32,
                            manifest: handle.or(o.u64("manifest")).unwrap_or(0),
                            subscribed_by: by,
                            legacy: handle.is_some(),
                        },
                    );
                }
            }
        }
        Record { installed }
    }

    fn save(&self, ws: &Path, app: AppId) -> std::io::Result<()> {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        let mut installed = vdf::Obj::default();
        let mut details = vdf::Obj::default();
        for (id, i) in &self.installed {
            let id = id.to_string();
            let manifest = |o: vdf::Obj| if i.legacy { o.with("manifest", NO_MANIFEST).with("ugchandle", i.manifest.to_string()) } else { o.with("manifest", i.manifest.to_string()) };
            installed = installed.with_obj(&id, manifest(vdf::Obj::default().with("size", i.size.to_string()).with("timeupdated", i.updated.to_string())));
            let detail = manifest(vdf::Obj::default())
                .with("timeupdated", i.updated.to_string())
                .with("timetouched", now.to_string())
                .with("subscribedby", i.subscribed_by.to_string());
            details = details.with_obj(&id, detail);
        }
        let total: u64 = self.installed.values().map(|i| i.size).sum();
        let doc = vdf::Obj::default().with_obj(
            "AppWorkshop",
            vdf::Obj::default()
                .with("appid", app.to_string())
                .with("SizeOnDisk", total.to_string())
                .with("NeedsUpdate", "0")
                .with("NeedsDownload", "0")
                .with("TimeLastUpdated", now.to_string())
                .with("TimeLastAppRan", now.to_string())
                .with_obj("WorkshopItemsInstalled", installed)
                .with_obj("WorkshopItemDetails", details),
        );
        std::fs::create_dir_all(ws)?;
        std::fs::write(ws.join(format!("appworkshop_{app}.acf")), vdf::write(&doc))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_library_of_an_install() {
        let lib = PathBuf::from("Games").join("SteamLibrary");
        let p = lib.join("steamapps").join("common").join("Human Fall Flat");
        assert_eq!(library_of(&p), Some(lib));
        assert_eq!(library_of(&PathBuf::from("Games").join("Somewhere")), None);
        #[cfg(windows)]
        {
            let wp = Path::new(r"D:\Games\SteamLibrary\steamapps\common\Human Fall Flat");
            assert_eq!(library_of(wp), Some(PathBuf::from(r"D:\Games\SteamLibrary")));
            assert_eq!(library_of(Path::new(r"C:\Games\Somewhere")), None);
        }
    }

    #[test]
    fn a_subscription_has_what_the_page_of_a_game_shows() {
        let child = |id| published_file_details::Child { publishedfileid: Some(id), ..Default::default() };
        let d = PublishedFileDetails { result: Some(1), publishedfileid: Some(7), title: Some("A mod".into()), file_size: Some(9), time_subscribed: Some(20), children: vec![child(3), child(4)], ..Default::default() };
        let one = listed(7, 0, &d);
        assert_eq!((one.entry.id, one.entry.title.as_str(), one.entry.size, one.since, &one.needs[..], one.by_game), (7, "A mod", 9, 20, &[3, 4][..], false));
        assert_eq!(listed(7, 30, &d).since, 30, "the list of the account knows best");
        // Taken away, and nothing is said of it: the account has it still.
        let gone = listed(8, 5, &PublishedFileDetails { result: Some(9), title: Some("?".into()), ..Default::default() });
        assert_eq!((gone.entry.id, gone.entry.title.as_str(), gone.since), (8, "", 5));
        assert!(listed(7, 0, &PublishedFileDetails { file_type: Some(15), ..d }).by_game);
    }

    /// What Steam's servers hold, and the changes they were asked for.
    #[cfg(target_os = "linux")]
    #[derive(Default)]
    struct Servers {
        list: Vec<(u64, u32)>,
        refuse: bool,
        asked: Vec<String>,
    }

    #[cfg(target_os = "linux")]
    impl Servers {
        const COLLECTION: [u64; 2] = [1, 4];

        fn answer(&mut self, method: &str, body: &[u8]) -> (i32, Vec<u8>) {
            use prost::Message;
            match method {
                "PublishedFile.GetUserFiles#1" => {
                    let item = |n: &(u64, u32)| PublishedFileDetails { publishedfileid: Some(n.0), time_subscribed: Some(n.1), ..Default::default() };
                    return (1, CPublishedFileGetUserFilesResponse { total: Some(self.list.len() as u32), publishedfiledetails: self.list.iter().map(item).collect(), ..Default::default() }.encode_to_vec());
                }
                "PublishedFile.GetDetails#1" => return (1, Vec::new()),
                "PublishedFile.Unsubscribe#1" => {
                    let id = CPublishedFileUnsubscribeRequest::decode(body).unwrap().publishedfileid();
                    self.asked.push(format!("leave {id}"));
                    // Nobody knows item 9.
                    if id == 9 {
                        return (9, Vec::new());
                    }
                    self.list.retain(|n| n.0 != id);
                }
                "PublishedFile.SetSubscriptionListFromCollection#1" => {
                    let ask = CPublishedFileSetSubscriptionListFromCollectionRequest::decode(body).unwrap();
                    self.asked.push(format!("{} of {} in list {}, add only: {}", ask.publishedfileid(), ask.appid(), ask.list_type(), ask.add_only()));
                    if self.refuse {
                        return (2, Vec::new());
                    }
                    self.list.retain(|n| ask.add_only() || Self::COLLECTION.contains(&n.0));
                    let new: Vec<u64> = Self::COLLECTION.into_iter().filter(|id| self.list.iter().all(|n| n.0 != *id)).collect();
                    new.into_iter().for_each(|id| self.list.insert(0, (id, 100)));
                }
                m if m.starts_with("PublishedFile.") => self.asked.push(m.into()),
                _ => {}
            }
            (1, Vec::new())
        }
    }

    /// The commands of a page, up to Steam and to what is on the disk.
    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn subscriptions_change_at_steam_and_on_this_computer() {
        use crate::{Command, Event};
        use local::subscriptions::{Subscription, change, load};
        use std::sync::Mutex;
        use tokio::sync::mpsc;
        const APP: AppId = 4_000_700_001;
        const ME: SteamId = 76561197960265728 + 700_001;
        let root = tempfile::tempdir().unwrap();
        let (steam, ws) = (root.path().to_path_buf(), root.path().join("steamapps/workshop"));
        std::fs::create_dir_all(steam.join("steamapps/common/Invented")).unwrap();
        std::fs::write(steam.join(format!("steamapps/appmanifest_{APP}.acf")), format!("\"AppState\" {{ \"appid\" \"{APP}\" \"name\" \"Invented\" \"installdir\" \"Invented\" \"StateFlags\" \"4\" }}")).unwrap();
        let mut record = Record { installed: BTreeMap::new() };
        for id in 1..=3 {
            record.installed.insert(id, Installed { size: 1, updated: 5, manifest: 7, subscribed_by: ME, legacy: false });
            std::fs::create_dir_all(ws.join(format!("content/{APP}/{id}"))).unwrap();
        }
        record.save(&ws, APP).unwrap();
        let sub = |id, since, disabled| Subscription { id, since, disabled };
        change(&steam, 700_001, APP, |list| *list = vec![sub(2, 20, true), sub(1, 10, false)]).unwrap();
        // While Steam runs on the computer of this test, the list stays as it is.
        let free = !crate::launch::steam_or_host_running();
        let listed = || load(&steam, 700_001, APP);
        let files = || (1..=3).filter(|id| ws.join(format!("content/{APP}/{id}")).exists()).collect::<Vec<_>>();

        let servers = Arc::new(Mutex::new(Servers { list: vec![(3, 30), (2, 20), (1, 10)], ..Default::default() }));
        let (conn, mut sent) = Connection::loopback();
        conn.set_session(1, 1);
        let (_notes, notes) = mpsc::unbounded_channel();
        let (server, answers) = (conn.clone(), servers.clone());
        tokio::spawn(async move {
            while let Some(bytes) = sent.recv().await {
                let p = net::Packet::decode(&bytes).unwrap().unwrap();
                let (code, body) = answers.lock().unwrap().answer(p.header.target_job_name(), &p.body);
                if p.header.jobid_source.is_some() {
                    let header = CMsgProtoBufHeader { jobid_target: p.header.jobid_source, eresult: Some(code), ..Default::default() };
                    server.receive(net::Packet { header, body, ..p });
                }
            }
        });
        let (commands, inbox) = mpsc::unbounded_channel();
        let (out, mut events) = mpsc::unbounded_channel();
        let session = tokio::spawn(async move {
            let sink: crate::Sink = Arc::new(move |e| _ = out.send(e));
            let _ = crate::session::signed_in(Some((conn, notes)), inbox, sink, ME).await;
        });
        let mut ask = async |command| {
            commands.send(command).unwrap();
            let answer = async {
                loop {
                    match events.recv().await.expect("the session goes on") {
                        Event::Subscriptions { result, .. } => return (result.unwrap().len(), 0, 0),
                        Event::WorkshopChangeDone { on, off, failed, .. } => return (on, off, failed),
                        _ => {}
                    }
                }
            };
            tokio::time::timeout(Duration::from_secs(20), answer).await.expect("an answer")
        };
        let asked = || std::mem::take(&mut servers.lock().unwrap().asked);

        commands.send(Command::CloudSettings { steam_root: Some(steam.clone()), disabled: Vec::new() }).unwrap();
        assert_eq!(ask(Command::LoadSubscriptions { app_id: APP, language: "english".into() }).await, (3, 0, 0));
        if free {
            assert_eq!(listed(), [sub(3, 30, false), sub(2, 20, true), sub(1, 10, false)], "a start without a connection has the new item too");
        }

        assert_eq!(ask(Command::WorkshopChange { app_id: APP, change: Change::Leave(vec![2, 9]) }).await, (0, 1, 1));
        assert_eq!((asked(), files()), (vec!["leave 2".to_owned(), "leave 9".into()], vec![1, 3]));
        if free {
            assert_eq!(listed(), [sub(3, 30, false), sub(1, 10, false)]);
        }

        // A collection is one question, whatever it changes, and nothing goes when Steam refuses.
        let collection = |only| Command::WorkshopChange { app_id: APP, change: Change::Collection { id: 77, count: 2, only } };
        servers.lock().unwrap().refuse = true;
        assert_eq!(ask(collection(true)).await, (0, 0, 2));
        assert_eq!((asked(), files()), (vec![format!("77 of {APP} in list 1, add only: false")], vec![1, 3]));
        servers.lock().unwrap().refuse = false;
        assert_eq!(ask(collection(false)).await, (1, 0, 0));
        assert_eq!((asked(), files()), (vec![format!("77 of {APP} in list 1, add only: true")], vec![1, 3]));
        assert_eq!(ask(collection(true)).await, (0, 1, 0));
        assert_eq!((asked().len(), files()), (1, vec![1]));
        session.abort();
    }

    #[test]
    fn record_round_trips() {
        let dir = std::env::temp_dir().join(format!("sir-ws-{}", std::process::id()));
        let mut r = Record { installed: BTreeMap::new() };
        r.installed.insert(42, Installed { size: 10, updated: 5, manifest: 7, subscribed_by: 9, legacy: false });
        r.save(&dir, 477160).unwrap();
        let back = Record::load(&dir, 477160);
        let i = &back.installed[&42];
        assert_eq!((i.size, i.updated, i.manifest, i.subscribed_by), (10, 5, 7, 9));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn items_go_with_their_line_in_the_record_and_one_change_waits_for_another() {
        let root = tempfile::tempdir().unwrap();
        let (library, ws) = (root.path(), root.path().join("steamapps/workshop"));
        let mut r = Record { installed: BTreeMap::new() };
        for id in 1..=20 {
            r.installed.insert(id, Installed { size: 1, updated: 5, manifest: 7, subscribed_by: 9, legacy: false });
            std::fs::create_dir_all(ws.join(format!("content/10/{id}"))).unwrap();
        }
        r.save(&ws, 10).unwrap();
        // Ten changes at once: none of them forgets what another one did.
        futures_util::future::join_all((1..=10).map(|id| remove(10, library, vec![id]))).await;
        assert_eq!(Record::load(&ws, 10).installed.into_keys().collect::<Vec<_>>(), (11..=20).collect::<Vec<_>>());
        assert_eq!(std::fs::read_dir(ws.join("content/10")).unwrap().count(), 10);
        let held = turn(library, 10).lock_owned().await;
        assert!(turn(library, 10).try_lock().is_err() && turn(library, 11).try_lock().is_ok());
        drop(held);
    }

    /// A record in the form that Steam gives it, with a legacy item and one of a depot.
    #[test]
    fn a_legacy_item_that_steam_installed_is_known() {
        let ws = tempfile::tempdir().unwrap();
        let acf = ws.path().join("appworkshop_322330.acf");
        let item = r#""manifest" "-1" "ugchandle" "796488803078597442" "timeupdated" "1560219401""#;
        let text = format!(r#""AppWorkshop" {{
            "WorkshopItemsInstalled" {{ "42" {{ "size" "5" {item} }} "7" {{ "size" "1" "timeupdated" "1" "manifest" "9" }} }}
            "WorkshopItemDetails" {{ "42" {{ {item} "timetouched" "1" "subscribedby" "3" }} "7" {{ "manifest" "9" "timeupdated" "1" }} }} }}"#);
        std::fs::write(&acf, text).unwrap();
        let handle = 796488803078597442;
        let dir = ws.path().join("content/322330/42");
        std::fs::create_dir_all(&dir).unwrap();
        for _ in 0..2 {
            let record = Record::load(ws.path(), 322330);
            let (old, new) = (&record.installed[&42], &record.installed[&7]);
            assert_eq!((old.size, old.updated, old.manifest, old.subscribed_by, old.legacy), (5, 1560219401, handle, 3, true));
            assert_eq!((new.manifest, new.legacy), (9, false));
            // Not without its file.
            let _ = std::fs::remove_file(dir.join("796488803078597442_legacy.bin"));
            assert!(!old.is_current(&dir, handle, true, 1560219401));
            std::fs::write(dir.join("796488803078597442_legacy.bin"), b"file").unwrap();
            assert!(old.is_current(&dir, handle, true, 1560219401));
            assert!(!old.is_current(&dir, handle, true, 1560219402) && !old.is_current(&dir, 9, true, 1) && !old.is_current(&dir, handle, false, 1));
            assert!(new.is_current(&dir, 9, false, 1));
            // Ours has the same keys in both places.
            record.save(ws.path(), 322330).unwrap();
            let doc = vdf::parse(&std::fs::read_to_string(&acf).unwrap()).unwrap();
            for part in ["WorkshopItemsInstalled", "WorkshopItemDetails"] {
                let of = |id: &str| doc.path(&["AppWorkshop", part, id]).map(|o| (o.str("manifest").unwrap().to_string(), o.str("ugchandle").map(str::to_string))).unwrap();
                assert_eq!(of("42"), ("-1".into(), Some("796488803078597442".into())));
                assert_eq!(of("7"), ("9".into(), None));
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn rejects_symlinked_workshop_content_dir() {
        let root = std::env::temp_dir().join(format!("sir-ws-sym-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let ws = root.join("workshop");
        let outside = root.join("outside");
        std::fs::create_dir_all(&ws).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        std::os::unix::fs::symlink(&outside, ws.join("content")).unwrap();
        assert!(depot::install::resolve_inside(&ws, "content/477160/99").is_err());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn sync_options_defaults() {
        let opts = SyncOptions::default();
        assert_eq!(opts.concurrency, 16);
        assert_eq!(opts.limit_kbps, 0);
        assert_eq!(opts.preferred_host, None);
    }

    #[test]
    fn workshop_progress_sets_concurrency_and_limit() {
        use std::sync::atomic::Ordering;

        let p0 = workshop_progress(0, 0);
        assert_eq!(p0.concurrency.load(Ordering::Relaxed), 16);
        assert_eq!(p0.limit_kbps.load(Ordering::Relaxed), 0);
        assert!(p0.waited_for.load(Ordering::Relaxed), "a network cut isn't waited out");

        let p_valid = workshop_progress(24, 5_000);
        assert_eq!(p_valid.concurrency.load(Ordering::Relaxed), 24);
        assert_eq!(p_valid.limit_kbps.load(Ordering::Relaxed), 5_000);

        let p_clamped = workshop_progress(128, 12_345);
        assert_eq!(p_clamped.concurrency.load(Ordering::Relaxed), 64);
        assert_eq!(p_clamped.limit_kbps.load(Ordering::Relaxed), 12_345);
    }
}
