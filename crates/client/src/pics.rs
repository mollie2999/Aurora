//! Resolving owned licenses into named apps via PICS (Steam's product info service).
//!
//! licenses -> package info (binary KV, lists app ids) -> app access tokens
//! -> app info (text KV with name, type, launch options).

use crate::Error;
use model::{AppId, LaunchOption, OwnedApp};
use net::{Connection, emsg};
use proto::*;
use serde::{Deserialize, Serialize};
use sha1::{Digest, Sha1};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::io::Read;
use std::time::Duration;

type Result<T> = std::result::Result<T, Error>;

/// App types shown in the library.
const LIBRARY_TYPES: &[&str] = &["game", "demo", "application", "tool", "music", "video", "dlc"];

/// Bump when [`parse_app`] reads something new, so saved libraries are
/// fetched again in full instead of missing the new field.
const PARSE_VERSION: u32 = 8;
/// The package that every Steam account has. It holds demos, free games and
/// tools that Steam doesn't count as yours.
const EVERYONE: u32 = 0;
/// Steam's number for packages that anybody can add for free.
const FREE_ON_DEMAND: u64 = 12;
/// A full refresh at least this often, whatever the change numbers say.
const FULL_EVERY: u64 = 7 * 24 * 60 * 60;

/// An owned package license, with the metadata PICS needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct License {
    pub package_id: u32,
    pub access_token: u64,
    /// Unix seconds. Steam omits it (or sends zero) for some licenses.
    pub created_at: Option<u64>,
    /// It is this account's, not lent in a family.
    pub own: bool,
    /// The package of the subscription that it came with.
    pub subscription: Option<u32>,
}

/// What the last library refresh found, so the next sign-in only asks
/// Steam for what changed since (PICS change numbers, like Steam's own
/// appinfo cache) instead of every app the account owns.
#[derive(Serialize, Deserialize, Default)]
#[serde(default)]
struct Cache {
    parse_version: u32,
    app_version: String,
    /// Unix seconds of the last full refresh.
    full_at: u64,
    change_number: u32,
    /// Each owned package's app ids.
    packages: BTreeMap<u32, Vec<AppId>>,
    /// Those of them that anybody can add for free.
    free: BTreeSet<u32>,
    /// Library apps, as resolved.
    apps: Vec<OwnedApp>,
    /// Other app ids already looked at (not shown in the library).
    others: BTreeSet<AppId>,
}

fn cache_path(steam_id: model::SteamId) -> std::path::PathBuf {
    crate::offline::dir(steam_id).join("pics.json")
}

/// A saved library with one package, number 1, that holds these games.
#[cfg(all(test, target_os = "linux"))]
pub(crate) fn save_library(steam_id: model::SteamId, apps: Vec<OwnedApp>) {
    let cache = Cache {
        parse_version: PARSE_VERSION,
        app_version: env!("CARGO_PKG_VERSION").into(),
        full_at: unix_now(),
        change_number: 1,
        packages: BTreeMap::from([(1, apps.iter().map(|a| a.app_id).collect())]),
        free: BTreeSet::new(),
        apps,
        others: BTreeSet::new(),
    };
    crate::offline::write(&cache_path(steam_id), &cache);
}

fn unix_now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// The library for these licenses. With a saved library, only the packages
/// and apps that changed since are fetched (falls back to everything).
pub async fn resolve(conn: &Connection, licenses: &[License], steam_id: model::SteamId) -> Result<Vec<OwnedApp>> {
    let started = std::time::Instant::now();
    let path = cache_path(steam_id);
    let saved: Option<Cache> = crate::offline::read(&path)
        .filter(|c: &Cache| c.parse_version == PARSE_VERSION && c.app_version == env!("CARGO_PKG_VERSION") && c.change_number != 0)
        .filter(|c| unix_now().saturating_sub(c.full_at) < FULL_EVERY);
    let changes = changes_since(conn, saved.as_ref().map_or(0, |c| c.change_number)).await;
    let current = changes.as_ref().map(|c| c.current_change_number()).unwrap_or(0);
    let (cache, how) = match (saved, changes) {
        (Some(c), Ok(ch)) if !(ch.force_full_update() || ch.force_full_app_update() || ch.force_full_package_update()) => {
            let (c, fetched) = update(conn, licenses, c, &ch).await?;
            (c, format!("{fetched} changed (change {})", ch.current_change_number()))
        }
        _ => (full(conn, licenses).await?, "full refresh".to_string()),
    };
    let mut cache = cache;
    cache.change_number = current;
    cache.parse_version = PARSE_VERSION;
    cache.app_version = env!("CARGO_PKG_VERSION").to_string();
    let acquisitions = app_acquisition_times(licenses, &cache.packages);
    let mut apps = cache.apps.clone();
    annotate_acquired(&mut apps, &acquisitions);
    let everyone = everyone_only(licenses, &cache.packages);
    let removals = removals(licenses, &cache.packages, &cache.free);
    for app in &mut apps {
        app.everyone = everyone.contains(&app.app_id);
        app.removal = removals.get(&app.app_id).copied().unwrap_or_default();
    }
    if current != 0 {
        tokio::task::spawn_blocking(move || crate::offline::write(&path, &cache));
    }
    apps.sort_by_key(|a| a.name.to_lowercase());
    tracing::info!("library: {} apps in {:.1} s ({how})", apps.len(), started.elapsed().as_secs_f32());
    Ok(apps)
}

async fn changes_since(conn: &Connection, since: u32) -> Result<CMsgClientPicsChangesSinceResponse> {
    let req = CMsgClientPicsChangesSinceRequest { since_change_number: Some(since), send_app_info_changes: Some(true), send_package_info_changes: Some(true), ..Default::default() };
    Ok(conn.request(emsg::CLIENT_PICS_CHANGES_SINCE_REQUEST, &req).await?.body()?)
}

/// Everything, from scratch.
async fn full(conn: &Connection, licenses: &[License]) -> Result<Cache> {
    let (packages, free) = package_apps(conn, licenses).await?;
    let ids: BTreeSet<AppId> = packages.values().flatten().copied().collect();
    tracing::info!("{} licenses -> {} app ids", licenses.len(), ids.len());
    let mut cache = Cache { packages, free, full_at: unix_now(), ..Default::default() };
    fetch_apps(conn, &mut cache, ids.into_iter().collect()).await?;
    Ok(cache)
}

/// Only what changed: new or changed packages, then new or changed apps.
async fn update(conn: &Connection, licenses: &[License], mut cache: Cache, ch: &CMsgClientPicsChangesSinceResponse) -> Result<(Cache, usize)> {
    let changed_packages: HashSet<u32> = ch.package_changes.iter().map(|p| p.packageid()).collect();
    let stale = stale_packages(&mut cache, licenses, &changed_packages);
    if !stale.is_empty() {
        let (fresh, free) = package_apps(conn, &stale).await?;
        // One that Steam didn't describe keeps what is known, or is asked for again.
        cache.free.retain(|p| !fresh.contains_key(p));
        cache.free.extend(free);
        cache.packages.extend(fresh);
    }
    let changed_apps: HashSet<AppId> = ch.app_changes.iter().map(|a| a.appid()).collect();
    let fetch = apps_to_fetch(&mut cache, &changed_apps);
    let n = fetch.len();
    if n > 0 {
        fetch_apps(conn, &mut cache, fetch).await?;
    }
    Ok((cache, n))
}

/// Forget packages no longer owned; the owned ones that are new or changed.
fn stale_packages(cache: &mut Cache, licenses: &[License], changed: &HashSet<u32>) -> Vec<License> {
    let owned: HashSet<u32> = licenses.iter().map(|l| l.package_id).collect();
    cache.packages.retain(|p, _| owned.contains(p));
    cache.free.retain(|p| owned.contains(p));
    licenses.iter().copied().filter(|l| !cache.packages.contains_key(&l.package_id) || changed.contains(&l.package_id)).collect()
}

/// Newest license creation time per app, through the owned package -> app map.
fn app_acquisition_times(licenses: &[License], packages: &BTreeMap<u32, Vec<AppId>>) -> BTreeMap<AppId, u64> {
    let mut out: BTreeMap<AppId, u64> = BTreeMap::new();
    for license in licenses {
        let Some(created) = license.created_at.filter(|t| *t > 0) else { continue };
        let Some(apps) = packages.get(&license.package_id) else { continue };
        for app in apps {
            out.entry(*app).and_modify(|time| *time = (*time).max(created)).or_insert(created);
        }
    }
    out
}

/// The apps that come only with the package that every account has. None while a
/// package isn't known: better a demo too many than a bought game that is gone.
fn everyone_only(licenses: &[License], packages: &BTreeMap<u32, Vec<AppId>>) -> HashSet<AppId> {
    let unread: Vec<u32> = licenses.iter().map(|l| l.package_id).filter(|p| *p != EVERYONE && !packages.contains_key(p)).collect();
    if !unread.is_empty() {
        tracing::warn!("library: no answer about {} packages ({:?}), so the demos every account has are listed too", unread.len(), &unread[..unread.len().min(10)]);
        return HashSet::new();
    }
    let mine: HashSet<AppId> = packages.iter().filter(|(p, _)| **p != EVERYONE).flat_map(|(_, apps)| apps).copied().collect();
    packages.get(&EVERYONE).into_iter().flatten().copied().filter(|app| !mine.contains(app)).collect()
}

/// What the account may give up, and how. Nothing while Steam hasn't described a
/// package of the account: it may be the one with which a game was bought.
fn removals(licenses: &[License], packages: &BTreeMap<u32, Vec<AppId>>, free: &BTreeSet<u32>) -> HashMap<AppId, model::Removal> {
    let mut brings: HashMap<AppId, Vec<&License>> = HashMap::new();
    for license in licenses.iter().filter(|l| l.own && l.package_id != EVERYONE) {
        let Some(apps) = packages.get(&license.package_id) else { return HashMap::new() };
        for app in apps {
            brings.entry(*app).or_default().push(license);
        }
    }
    brings.into_iter().map(|(app, brings)| (app, removal(app, &brings, packages, free))).collect()
}

/// Whether the account may give an app up. As in Steam's client, everything that
/// brings the app has to be free or, all of it, from a subscription: one that was
/// bought keeps it, and what every account has can't be given up.
fn removal(app: AppId, brings: &[&License], packages: &BTreeMap<u32, Vec<AppId>>, free: &BTreeSet<u32>) -> model::Removal {
    if brings.iter().all(|l| l.subscription.is_none() && free.contains(&l.package_id)) {
        return model::Removal::Free;
    }
    // shortcut: the subscription is known by the first app of its package.
    let master = brings.first().and_then(|l| l.subscription).filter(|_| brings.iter().all(|l| l.subscription.is_some()));
    match master.and_then(|p| packages.get(&p)).and_then(|apps| apps.first()) {
        Some(master) if *master != app => model::Removal::Subscription(*master),
        _ => model::Removal::No,
    }
}

fn annotate_acquired(apps: &mut [OwnedApp], acquisitions: &BTreeMap<AppId, u64>) {
    for app in apps {
        app.acquired_at = acquisitions.get(&app.app_id).copied();
    }
}

/// Forget apps no longer owned and changed ones; the apps to fetch (new or changed).
fn apps_to_fetch(cache: &mut Cache, changed: &HashSet<AppId>) -> Vec<AppId> {
    let ids: BTreeSet<AppId> = cache.packages.values().flatten().copied().collect();
    let known: HashSet<AppId> = cache.apps.iter().map(|a| a.app_id).chain(cache.others.iter().copied()).collect();
    let fetch: Vec<AppId> = ids.iter().copied().filter(|id| !known.contains(id) || changed.contains(id)).collect();
    let refetch: HashSet<AppId> = fetch.iter().copied().collect();
    cache.apps.retain(|a| ids.contains(&a.app_id) && !refetch.contains(&a.app_id));
    cache.others.retain(|id| ids.contains(id) && !refetch.contains(id));
    fetch
}

/// Fetch these apps' info into the cache: library apps, and the rest as
/// "seen" so they aren't asked for again until they change.
async fn fetch_apps(conn: &Connection, cache: &mut Cache, ids: Vec<AppId>) -> Result<()> {
    let tokens = app_tokens(conn, &ids).await?;
    let (apps, failed) = app_info(conn, &ids, &tokens).await?;
    if !failed.is_empty() {
        tracing::warn!("library: no info for {} apps this time: {failed:?}", failed.len());
    }
    store_apps(cache, ids, apps, &failed);
    Ok(())
}

/// Sort fetched apps into the cache. `failed` ones stay unknown, so the next
/// sign-in asks for them again: remembered as "seen" they would be missing
/// from the library (and unable to start) until the next full refresh.
fn store_apps(cache: &mut Cache, ids: Vec<AppId>, apps: Vec<OwnedApp>, failed: &[AppId]) {
    let got: HashSet<AppId> = apps.iter().map(|a| a.app_id).collect();
    for a in apps {
        if LIBRARY_TYPES.contains(&a.kind.as_str()) {
            cache.apps.push(a);
        } else {
            cache.others.insert(a.app_id);
        }
    }
    cache.others.extend(ids.into_iter().filter(|id| !got.contains(id) && !failed.contains(id)));
}

async fn product_info(
    conn: &Connection,
    req: &CMsgClientPicsProductInfoRequest,
) -> Result<Vec<CMsgClientPicsProductInfoResponse>> {
    conn.request_many_decoded(
        emsg::CLIENT_PICS_PRODUCT_INFO_REQUEST,
        req,
        |r: &CMsgClientPicsProductInfoResponse| !r.response_pending(),
    )
    .await
    .map_err(Error::from)
}

/// Each package's app ids. Those that Steam doesn't describe are asked for once
/// more, and then left out.
async fn package_apps(conn: &Connection, licenses: &[License]) -> Result<(BTreeMap<u32, Vec<AppId>>, BTreeSet<u32>)> {
    let (mut out, mut free) = read_packages(conn, licenses).await?;
    let missing: Vec<License> = licenses.iter().copied().filter(|l| !out.contains_key(&l.package_id)).collect();
    if !missing.is_empty() {
        let (more, more_free) = read_packages(conn, &missing).await?;
        out.extend(more);
        free.extend(more_free);
    }
    Ok((out, free))
}

/// The apps of these packages, and which packages are free.
async fn read_packages(conn: &Connection, licenses: &[License]) -> Result<(BTreeMap<u32, Vec<AppId>>, BTreeSet<u32>)> {
    let mut out: BTreeMap<u32, Vec<AppId>> = BTreeMap::new();
    let mut free = BTreeSet::new();
    for chunk in licenses.chunks(500) {
        let req = CMsgClientPicsProductInfoRequest {
            packages: chunk
                .iter()
                .map(|license| c_msg_client_pics_product_info_request::PackageInfo {
                    packageid: Some(license.package_id),
                    access_token: Some(license.access_token),
                })
                .collect(),
            ..Default::default()
        };
        for resp in product_info(conn, &req).await? {
            for pkg in resp.packages {
                // Buffer is a u32 package id followed by binary KV.
                let id = pkg.packageid();
                let Some(buf) = pkg.buffer.filter(|b| b.len() > 4) else { continue };
                let Ok(kv) = vdf::binary::parse(&buf[4..]) else { continue };
                let list = out.entry(id).or_default();
                for (_, v) in kv.iter() {
                    if v.get("billingtype").and_then(|b| b.as_str()?.parse().ok()) == Some(FREE_ON_DEMAND) {
                        free.insert(id);
                    }
                    let Some(apps) = v.get("appids").and_then(|a| a.as_obj()) else { continue };
                    list.extend(apps.iter().filter_map(|(_, a)| a.as_str()?.parse::<AppId>().ok()));
                }
            }
        }
    }
    Ok((out, free))
}

async fn app_tokens(conn: &Connection, ids: &[AppId]) -> Result<HashMap<AppId, u64>> {
    let mut out = HashMap::new();
    for chunk in ids.chunks(500) {
        let reply = conn
            .request(
                emsg::CLIENT_PICS_ACCESS_TOKEN_REQUEST,
                &CMsgClientPicsAccessTokenRequest { appids: chunk.to_vec(), packageids: vec![] },
            )
            .await?;
        let resp: CMsgClientPicsAccessTokenResponse = reply.body()?;
        out.extend(resp.app_access_tokens.iter().map(|t| (t.appid(), t.access_token())));
    }
    Ok(out)
}

/// These apps' info, and the apps whose separate download failed.
async fn app_info(
    conn: &Connection,
    ids: &[AppId],
    tokens: &HashMap<AppId, u64>,
) -> Result<(Vec<OwnedApp>, Vec<AppId>)> {
    use futures_util::stream::{self, StreamExt, TryStreamExt};
    let http = crate::http();
    // A few batches at once instead of one after another.
    let requests: Vec<CMsgClientPicsProductInfoRequest> = ids
        .chunks(200)
        .map(|chunk| CMsgClientPicsProductInfoRequest {
            apps: chunk
                .iter()
                .map(|&id| c_msg_client_pics_product_info_request::AppInfo {
                    appid: Some(id),
                    access_token: tokens.get(&id).copied(),
                    only_public_obsolete: None,
                })
                .collect(),
            ..Default::default()
        })
        .collect();
    let replies: Vec<Vec<CMsgClientPicsProductInfoResponse>> =
        stream::iter(requests.into_iter().map(|req| {
            let conn = conn.clone();
            async move { product_info(&conn, &req).await }
        }))
        .buffer_unordered(4)
        .try_collect()
        .await?;
    let mut out = Vec::new();
    let mut remote = Vec::new();
    for resp in replies.into_iter().flatten() {
        let host = resp.http_host.clone().filter(|h| !h.is_empty());
        for app in resp.apps {
            let id = app.appid();
            match app.buffer.as_deref().filter(|b| !b.is_empty()) {
                Some(buf) => {
                    if let Some(a) = parse_app(id, String::from_utf8_lossy(buf).trim_end_matches('\0')) {
                        out.push(a);
                    }
                }
                // Large entries are served over HTTP instead of inline.
                None => {
                    if let (Some(h), Some(sha)) = (host.clone(), app.sha.clone()) {
                        remote.push((id, h, sha));
                    }
                }
            }
        }
    }
    // Those downloads run 16 at a time instead of one by one.
    let fetched: Vec<(AppId, Option<String>)> = stream::iter(remote.into_iter().map(|(id, h, sha)| {
        let http = http.clone();
        async move { (id, fetch_http(&http, &h, id, &sha).await) }
    }))
    .buffer_unordered(16)
    .collect()
    .await;
    let mut failed = Vec::new();
    for (id, text) in fetched {
        match text {
            Some(t) => out.extend(parse_app(id, t.trim_end_matches('\0'))),
            None => failed.push(id),
        }
    }
    Ok((out, failed))
}

/// One app's whole PICS app info (the `appinfo` object), with its access token.
pub async fn raw_app_info(conn: &Connection, id: AppId) -> Option<vdf::Obj> {
    let tokens = app_tokens(conn, &[id]).await.unwrap_or_default();
    let req = CMsgClientPicsProductInfoRequest {
        apps: vec![c_msg_client_pics_product_info_request::AppInfo { appid: Some(id), access_token: tokens.get(&id).copied(), only_public_obsolete: None }],
        ..Default::default()
    };
    let http = crate::http();
    for resp in product_info(conn, &req).await.ok()? {
        let host = resp.http_host.clone().filter(|h| !h.is_empty());
        if let Some(app) = resp.apps.into_iter().find(|a| a.appid() == id) {
            let text = match app.buffer.as_deref().filter(|b| !b.is_empty()) {
                Some(buf) => String::from_utf8_lossy(buf).into_owned(),
                None => fetch_http(&http, host.as_deref()?, id, app.sha.as_deref()?).await?,
            };
            return vdf::parse(text.trim_end_matches('\0')).ok()?.obj("appinfo").cloned();
        }
    }
    None
}

/// Names of any apps, from their public info (no ownership needed).
pub async fn names(conn: &Connection, ids: &[AppId]) -> Result<Vec<(AppId, String)>> {
    let (apps, _) = app_info(conn, ids, &HashMap::new()).await?;
    Ok(apps.into_iter().filter(|a| a.name != "Unknown").map(|a| (a.app_id, a.name)).collect())
}

/// `(dlc, parent game, name)` for the DLC among `ids`, from their public info.
pub async fn dlc_parents(conn: &Connection, ids: &[AppId]) -> Result<Vec<(AppId, AppId, String)>> {
    let (apps, _) = app_info(conn, ids, &HashMap::new()).await?;
    Ok(apps.into_iter().filter_map(|a| a.parent.map(|p| (a.app_id, p, a.name))).collect())
}

const MAX_PICS_COMPRESSED_BYTES: usize = 32 * 1024 * 1024;
const MAX_PICS_DECOMPRESSED_BYTES: usize = 64 * 1024 * 1024;

fn is_valid_http_host(host: &str) -> bool {
    if host.is_empty() || host.len() > 255 {
        return false;
    }
    if !host.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b':' | b'-')) {
        return false;
    }
    let name = match host.split_once(':') {
        Some((h, port)) => {
            if port.is_empty() || port.len() > 5 || !port.bytes().all(|b| b.is_ascii_digit()) {
                return false;
            }
            if port.parse::<u16>().ok().is_none_or(|p| p == 0) {
                return false;
            }
            h
        }
        None => host,
    };
    if name.is_empty() || name.starts_with('.') || name.ends_with('.') || name.contains("..") {
        return false;
    }
    name.split('.').all(|label| !label.is_empty() && !label.starts_with('-') && !label.ends_with('-'))
}

fn decode_and_verify_pics(bytes: &[u8], expected_sha: &[u8]) -> Option<String> {
    if expected_sha.len() != 20 {
        return None;
    }
    let mut decoded = Vec::new();
    if bytes.starts_with(&[0x1f, 0x8b]) {
        let mut gz = flate2::read::GzDecoder::new(bytes).take((MAX_PICS_DECOMPRESSED_BYTES + 1) as u64);
        gz.read_to_end(&mut decoded).ok()?;
        if decoded.len() > MAX_PICS_DECOMPRESSED_BYTES {
            return None;
        }
    } else {
        if bytes.len() > MAX_PICS_DECOMPRESSED_BYTES {
            return None;
        }
        decoded.extend_from_slice(bytes);
    }

    // Valve's PICS `app.sha` is the 20-byte SHA-1 of the uncompressed VDF
    // payload without its trailing NUL byte (`decoded[..len-1]`), matching
    // inline `app.buffer`; also accept an exact SHA-1 match on the raw
    // `.txt.gz` stream or uncompressed bytes without a NUL terminator.
    let without_nul = decoded.strip_suffix(b"\0").unwrap_or(&decoded);
    let matches_sha = Sha1::digest(without_nul).as_slice() == expected_sha
        || Sha1::digest(&decoded).as_slice() == expected_sha
        || Sha1::digest(bytes).as_slice() == expected_sha;
    if !matches_sha {
        return None;
    }
    Some(String::from_utf8_lossy(&decoded).into_owned())
}

async fn fetch_http(http: &reqwest::Client, host: &str, id: AppId, sha: &[u8]) -> Option<String> {
    if sha.len() != 20 || !is_valid_http_host(host) {
        return None;
    }
    let sha_hex: String = sha.iter().map(|b| format!("{b:02x}")).collect();
    let url = format!("https://{host}/appinfo/{id}/sha/{sha_hex}.txt.gz");
    let parsed = reqwest::Url::parse(&url).ok()?;
    if parsed.scheme() != "https" || !parsed.username().is_empty() || parsed.password().is_some() {
        return None;
    }
    let mut resp = tokio::time::timeout(Duration::from_secs(30), http.get(parsed).send())
        .await
        .ok()?
        .ok()?
        .error_for_status()
        .ok()?;
    if resp.url().scheme() != "https" {
        return None;
    }
    if resp.content_length().is_some_and(|len| len > MAX_PICS_COMPRESSED_BYTES as u64) {
        return None;
    }
    let mut bytes = Vec::with_capacity(resp.content_length().unwrap_or(0).min(256 * 1024) as usize);
    while let Some(chunk) = tokio::time::timeout(Duration::from_secs(30), resp.chunk()).await.ok()?.ok()? {
        if bytes.len().checked_add(chunk.len()).is_none_or(|n| n > MAX_PICS_COMPRESSED_BYTES) {
            return None;
        }
        bytes.extend_from_slice(&chunk);
    }
    decode_and_verify_pics(&bytes, sha)
}

fn parse_app(id: AppId, text: &str) -> Option<OwnedApp> {
    let kv = vdf::parse(text).ok()?;
    let info = kv.obj("appinfo")?;
    let common = info.obj("common")?;
    let launch = info
        .path(&["config", "launch"])
        .map(|l| {
            l.iter()
                .filter_map(|(_, v)| {
                    let o = v.as_obj()?;
                    Some(LaunchOption {
                        executable: o.str("executable").unwrap_or_default().into(),
                        arguments: o.str("arguments").unwrap_or_default().into(),
                        working_dir: o.str("workingdir").unwrap_or_default().into(),
                        description: o.str("description").unwrap_or_default().into(),
                        os_list: o
                            .obj("config")
                            .and_then(|c| c.str("oslist"))
                            .unwrap_or_default()
                            .into(),
                        beta_key: o
                            .obj("config")
                            .and_then(|c| c.str("betakey"))
                            .unwrap_or_default()
                            .into(),
                        kind: o.str("type").unwrap_or_default().to_lowercase(),
                        arch: o.obj("config").and_then(|c| c.str("osarch")).unwrap_or_default().into(),
                        dlc: o.obj("config").and_then(|c| c.u64("ownsdlc")).map(|id| id as AppId).filter(|id| *id != 0),
                        localized: o.obj("description_loc").map(|l| l.iter().filter_map(|(k, v)| Some((k.to_owned(), v.as_str()?.to_owned()))).collect()).unwrap_or_default(),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    Some(OwnedApp {
        app_id: id,
        name: common.str("name").unwrap_or("Unknown").to_string(),
        kind: common.str("type").unwrap_or_default().to_lowercase(),
        launch,
        icon: common.str("icon").or(common.str("clienticon")).filter(|s| !s.is_empty()).map(String::from),
        parent: common.u64("parent").map(|p| p as AppId).filter(|p| *p != 0),
        install_dir: info.path(&["config"]).and_then(|c| c.str("installdir")).unwrap_or_default().to_string(),
        install_script: info.path(&["extended"]).and_then(|e| e.str("installscript")).filter(|s| !s.is_empty()).map(String::from),
        depots: parse_depots(info),
        branches: parse_branches(info),
        cloud: parse_cloud(info),
        store_assets: common.obj("header_image").is_some() || common.str("store_asset_mtime").is_some() || common.obj("library_assets").is_some(),
        art: art_paths(common),
        logo: logo_place(common),
        released: common.u64("original_release_date").filter(|t| *t > 0).or(common.u64("steam_release_date")).filter(|t| *t > 0),
        metacritic: common.u64("metacritic_score").map(|n| n.min(100) as u8),
        reviews: (common.u64("review_score").unwrap_or(0).min(9) as u8, common.u64("review_percentage").unwrap_or(0).min(100) as u8),
        acquired_at: None,
        everyone: false,
        removal: Default::default(),
        categories: common.obj("category").map(|c| c.iter().filter_map(|(k, _)| k.strip_prefix("category_")?.parse().ok()).collect()).unwrap_or_default(),
        genres: ids(common, "genres"),
        deck: common.obj("steam_deck_compatibility").and_then(|d| d.u64("category")).unwrap_or(0) as u8,
        steam_os: common.obj("steam_deck_compatibility").and_then(|d| d.u64("steamos_compatibility")).unwrap_or(0) as u8,
        tags: ids(common, "store_tags"),
        languages: common.obj("supported_languages").map(|l| l.iter().map(|(k, _)| k.to_lowercase()).collect()).unwrap_or_default(),
        newer_linux_runtime: newer_linux_runtime(info),
        no_media_upload: common.u64("disable_user_media_upload") == Some(1),
        cd_key: cd_key(info),
        agreements: agreements(common),
        album: album(info),
    })
}

/// A numbered list of ids: `"store_tags" { "0" "19" "1" "492" }`.
fn ids(o: &vdf::Obj, key: &str) -> Vec<u32> {
    o.obj(key).map(|l| l.iter().filter_map(|(_, v)| v.as_str()?.parse().ok()).collect()).unwrap_or_default()
}

/// The tracks and pictures of a soundtrack.
fn album(info: &vdf::Obj) -> Option<model::Album> {
    let all = info.obj("albummetadata")?;
    let hash = |s: &str| (s.len() == 40 && s.bytes().all(|b| b.is_ascii_hexdigit())).then(|| s.to_owned());
    // English first; an album from elsewhere may have the name in its own language only.
    let artist = all.path(&["metadata", "artist"]).map(|a| {
        let named = |o: &vdf::Obj| o.iter().filter_map(|(_, v)| v.as_str()).find(|s| !s.trim().is_empty()).map(String::from);
        a.str("english").filter(|s| !s.trim().is_empty()).map(String::from).or_else(|| named(a)).unwrap_or_default()
    });
    let assets = all.obj("cdn_assets");
    let mut tracks: Vec<model::Track> = all
        .obj("tracks")
        .map(|t| t.iter().filter_map(|(_, v)| v.as_obj()).collect::<Vec<_>>())
        .unwrap_or_default()
        .into_iter()
        .map(|t| {
            let number = |key| t.u64(key).unwrap_or(0).min(u32::MAX.into()) as u32;
            model::Track {
                disc: number("discnumber").max(1),
                number: number("tracknumber"),
                name: crate::social::unescape(t.str("originalname").unwrap_or_default()),
                seconds: number("m").saturating_mul(60).saturating_add(number("s")),
            }
        })
        .collect();
    tracks.sort_by_key(|t| (t.disc, t.number));
    Some(model::Album {
        artist: artist.unwrap_or_default(),
        cover: assets.and_then(|a| hash(a.str("album_cover")?)),
        pictures: assets.and_then(|a| a.obj("album_additional_images")).map(|l| l.iter().filter_map(|(_, v)| hash(v.get("image")?.as_str()?)).collect()).unwrap_or_default(),
        tracks,
    })
}

/// The license agreements for playing. The Workshop has some of its own.
fn agreements(common: &vdf::Obj) -> Vec<model::Agreement> {
    let Some(all) = common.obj("eulas") else { return Vec::new() };
    let one = |o: &vdf::Obj| {
        let countries = o.str("countries").or(o.str("allowed_countries")).unwrap_or_default();
        Some(model::Agreement {
            id: o.str("id")?.to_owned(),
            url: o.str("url")?.to_owned(),
            version: o.u64("version").unwrap_or(0) as u32,
            countries: countries.split([',', ' ']).filter(|c| !c.is_empty()).map(String::from).collect(),
        })
    };
    all.iter().filter_map(|(_, v)| v.as_obj()).filter(|o| o.u64("required") != Some(0)).filter_map(one).collect()
}

fn cd_key(info: &vdf::Obj) -> Option<model::CdKey> {
    let extended = info.obj("extended")?;
    let on = |key| extended.u64(key).is_some_and(|n| n > 0);
    let (menu, start) = (on("ShowCDKeyInMenu"), on("ShowCDKeyOnLaunch"));
    (menu || start || extended.str("legacykeyregistrationmethod").is_some_and(|m| !m.is_empty())).then(|| model::CdKey {
        menu,
        start,
        copy: on("SupportsCDKeyCopyToClipboard"),
        of: extended.u64("legacykeyfromapp").map(|a| a as AppId).filter(|a| *a != 0),
        system: match info.path(&["common"]).and_then(|c| c.str("oslist")) {
            Some("windows") => 0,
            Some("macos") => -102,
            Some("linux") => -203,
            _ => -1,
        },
    })
}

/// Does Steam run the default branch's Linux build in a runtime newer than
/// scout (soldier, sniper, …)?
fn newer_linux_runtime(info: &vdf::Obj) -> bool {
    info.path(&["config", "app_mappings"]).is_some_and(|m| {
        m.iter().filter_map(|(_, v)| v.as_obj()).any(|o| {
            o.str("platform") == Some("linux")
                && o.str("branch").is_none_or(str::is_empty)
                && o.str("tool").is_some_and(|t| t.starts_with("SteamLinuxRuntime_") && t != "SteamLinuxRuntime_scout")
        })
    })
}

/// Art in Steam's newer layout ("<hash>/header.jpg"): the header, and the
/// library capsule, hero and logo from `library_assets_full`. English first.
fn art_paths(common: &vdf::Obj) -> Vec<String> {
    fn walk(o: &vdf::Obj, english: bool, out: &mut Vec<(bool, String)>) {
        for (k, v) in o.iter() {
            match v {
                vdf::Value::Str(s) if s.contains('/') => out.push((english || k == "english", s.clone())),
                vdf::Value::Obj(inner) => walk(inner, english || k == "english", out),
                _ => {}
            }
        }
    }
    let mut found = Vec::new();
    for key in ["header_image", "library_assets_full"] {
        if let Some(o) = common.obj(key) {
            walk(o, false, &mut found);
        }
    }
    // English versions win when a file has several languages.
    found.sort_by_key(|(english, _)| !*english);
    let mut seen = std::collections::HashSet::new();
    found.into_iter().filter(|(_, p)| seen.insert(p.rsplit('/').next().unwrap_or("").to_string())).map(|(_, p)| p).collect()
}

fn logo_place(common: &vdf::Obj) -> Option<model::LogoPlace> {
    let place = common.path(&["library_assets", "logo_position"]).or_else(|| common.path(&["library_assets_full", "library_logo", "logo_position"]))?;
    let percent = |key| place.str(key)?.parse::<f32>().ok().filter(|p| (1.0..=100.0).contains(p));
    Some(model::LogoPlace { pin: place.str("pinned_position")?.to_owned(), width: percent("width_pct")?, height: percent("height_pct")? })
}

/// The `ufs` section: Steam Cloud quota and Auto-Cloud save folders.
fn parse_cloud(info: &vdf::Obj) -> Option<model::CloudConfig> {
    let ufs = info.obj("ufs")?;
    let quota = ufs.u64("quota").unwrap_or(0);
    let save_files: Vec<model::SaveRule> = ufs
        .obj("savefiles")
        .map(|s| {
            s.iter()
                .filter_map(|(_, v)| {
                    let o = v.as_obj()?;
                    // Skip rules for other systems (keep Windows rules on Linux for Proton).
                    let platforms: Vec<String> = o.obj("platforms").map(|p| p.iter().filter_map(|(_, v)| v.as_str().map(|s| s.to_lowercase())).collect()).unwrap_or_default();
                    let want = platforms.is_empty()
                        || platforms.iter().any(|p| {
                            p == "all"
                                || p == "windows"
                                || (cfg!(target_os = "linux") && p == "linux")
                                || (cfg!(target_os = "macos") && p == "macos")
                        });
                    if !want {
                        return None;
                    }
                    Some(model::SaveRule {
                        root: o.str("root").unwrap_or_default().to_string(),
                        path: o.str("path").unwrap_or_default().to_string(),
                        pattern: o.str("pattern").unwrap_or("*").to_string(),
                        recursive: o.str("recursive") == Some("1"),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    let root_overrides: Vec<model::RootOverride> = ufs
        .obj("rootoverrides")
        .map(|ro| {
            ro.iter()
                .filter_map(|(_, v)| {
                    let o = v.as_obj()?;
                    let root = o.str("root").unwrap_or_default().to_string();
                    let use_instead = o.str("useinstead").unwrap_or_default().to_string();
                    if root.is_empty() || use_instead.is_empty() {
                        return None;
                    }
                    let path_transforms = o
                        .obj("pathtransforms")
                        .map(|pt| {
                            pt.iter()
                                .filter_map(|(_, tv)| {
                                    let to = tv.as_obj()?;
                                    Some(model::PathTransform {
                                        find: to.str("find").unwrap_or_default().to_string(),
                                        replace: to.str("replace").unwrap_or_default().to_string(),
                                    })
                                })
                                .collect()
                        })
                        .unwrap_or_default();
                    Some(model::RootOverride {
                        root,
                        os: o.str("os").unwrap_or_default().to_string(),
                        os_compare: o.str("oscompare").unwrap_or("=").to_string(),
                        use_instead,
                        add_path: o.str("addpath").unwrap_or_default().to_string(),
                        path_transforms,
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    (quota > 0 || !save_files.is_empty()).then_some(model::CloudConfig {
        quota,
        max_files: ufs.u64("maxnumfiles").unwrap_or(0) as u32,
        save_files,
        root_overrides,
    })
}

fn parse_depots(info: &vdf::Obj) -> Vec<model::DepotInfo> {
    let Some(depots) = info.obj("depots") else { return Vec::new() };
    // Proton Experimental keeps a part of itself in a depot of another app,
    // in its own folder. In a game such depots are redistributables, or
    // content that this parser has always left out.
    let tool = info.path(&["common"]).and_then(|c| c.str("type")).is_some_and(|t| t.eq_ignore_ascii_case("tool"));
    depots
        .iter()
        .filter_map(|(id, v)| {
            let id: u32 = id.parse().ok()?;
            let o = v.as_obj()?;
            let config = o.obj("config");
            let c = |k: &str| config.and_then(|c| c.str(k)).unwrap_or_default().to_string();
            let mut manifests = Vec::new();
            if let Some(m) = o.obj("manifests") {
                for (branch, val) in m.iter() {
                    // New format: { "gid": .., "size": .. }; old: plain gid.
                    let (gid, size) = match val {
                        vdf::Value::Obj(x) => (x.u64("gid").unwrap_or(0), x.u64("size").unwrap_or(0)),
                        vdf::Value::Str(s) => (s.parse().unwrap_or(0), 0),
                    };
                    if gid != 0 {
                        manifests.push((branch.to_string(), gid, size));
                    }
                }
            }
            Some(model::DepotInfo {
                id,
                os: c("oslist"),
                arch: c("osarch"),
                language: c("language"),
                realm: c("realm"),
                low_violence: c("lowviolence") == "1",
                dlc_app: o.u64("dlcappid").map(|d| d as AppId),
                shared_install: o.str("sharedinstall") == Some("1") || (!tool && o.u64("depotfromapp").is_some()),
                from_app: o.u64("depotfromapp").map(|a| a as AppId),
                high_quality: c("highqualityaudio") == "1",
                manifests,
            })
        })
        .collect()
}

fn parse_branches(info: &vdf::Obj) -> Vec<model::Branch> {
    let Some(branches) = info.path(&["depots", "branches"]) else { return Vec::new() };
    let mut out: Vec<model::Branch> = branches
        .iter()
        .filter_map(|(name, v)| {
            let o = v.as_obj()?;
            Some(model::Branch {
                name: name.to_string(),
                description: o.str("description").unwrap_or_default().to_string(),
                build_id: o.u64("buildid").unwrap_or(0),
                updated: o.u64("timeupdated").unwrap_or(0),
                password: o.str("pwdrequired") == Some("1"),
            })
        })
        .collect();
    out.sort_by_key(|b| (b.name != "public", std::cmp::Reverse(b.updated)));
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn finds_new_style_art() {
        // Like Rust's Warhammer Pack: art only under hashed folders.
        let text = r#""appinfo" { "common" { "name" "Pack" "type" "DLC"
            "header_image" { "english" "3833/header.jpg" "russian" "77aa/header.jpg" }
            "library_assets_full" { "library_capsule" { "image" { "english" "ac2f/library_600x900.jpg" } }
                "library_logo" { "image" { "english" "logo.png" } } } } }"#;
        let app = super::parse_app(3891560, text).unwrap();
        assert_eq!(app.art, vec!["3833/header.jpg".to_string(), "ac2f/library_600x900.jpg".to_string()]);
        for p in &app.art {
            model::art::remember(3891560, p);
        }
        assert!(model::art::header(3891560).ends_with("/store_item_assets/steam/apps/3891560/3833/header.jpg"));
        assert!(model::art::capsule(3891560).ends_with("/3891560/ac2f/library_600x900.jpg"));
        // Old-style apps keep the classic address.
        assert!(model::art::logo(3891560).ends_with("/steam/apps/3891560/logo.png"));
        assert!(model::art::capsule(3891561).ends_with("/steam/apps/3891561/library_600x900.jpg"));
    }

    #[test]
    fn finds_the_newest_name_of_a_cover() {
        let text = r#""appinfo" { "common" { "name" "New" "type" "Game"
            "library_assets_full" { "library_capsule" { "image" { "english" "5d0e/library_capsule.jpg" } } } } }"#;
        let app = super::parse_app(3891562, text).unwrap();
        assert_eq!(app.art, ["5d0e/library_capsule.jpg"]);
        model::art::remember(3891562, &app.art[0]);
        assert!(model::art::capsule(3891562).ends_with("/store_item_assets/steam/apps/3891562/5d0e/library_capsule.jpg"));
        // The usual name wins when app info has both.
        model::art::remember(3891562, "77aa/library_600x900.jpg");
        assert!(model::art::capsule(3891562).ends_with("/3891562/77aa/library_600x900.jpg"));
    }

    #[test]
    fn finds_the_place_of_the_logo() {
        let place = |position: &str| {
            let text = format!(r#""appinfo" {{ "common" {{ "name" "Game" "type" "Game" "library_assets" {{ "library_logo" "en" "logo_position" {{ {position} }} }} }} }}"#);
            super::parse_app(620, &text).unwrap().logo
        };
        let place_at = |pin: &str, width, height| Some(model::LogoPlace { pin: pin.into(), width, height });
        assert_eq!(place(r#""pinned_position" "CenterCenter" "width_pct" "38.5" "height_pct" "100""#), place_at("CenterCenter", 38.5, 100.0));
        assert_eq!(place(r#""pinned_position" "BottomLeft" "width_pct" "nan" "height_pct" "50""#), None);
        assert_eq!(place(r#""pinned_position" "BottomLeft""#), None);
    }

    #[test]
    fn parses_appinfo_text() {
        let text = r#""appinfo" { "appid" "440" "common" { "name" "Team Fortress 2" "type" "Game" }
            "config" { "launch" { "0" { "executable" "tf_win64.exe" "arguments" "-game tf"
            "config" { "oslist" "windows" } } } } }"#;
        let app = super::parse_app(440, text).unwrap();
        assert_eq!(app.name, "Team Fortress 2");
        assert_eq!(app.kind, "game");
        assert_eq!(app.launch[0].executable, "tf_win64.exe");
        assert_eq!(app.launch[0].beta_key, "");
    }

    #[test]
    fn parses_what_the_library_sorts_by() {
        let text = r#""appinfo" { "common" { "name" "Game" "type" "Game" "steam_release_date" "1600000000" "original_release_date" "1500000000"
            "metacritic_score" "87" "review_score" "8" "review_percentage" "91" } }"#;
        let app = super::parse_app(1, text).unwrap();
        assert_eq!((app.released, app.metacritic, app.reviews), (Some(1_500_000_000), Some(87), (8, 91)));
        let app = super::parse_app(1, r#""appinfo" { "common" { "name" "Game" "type" "Game" "original_release_date" "0" "steam_release_date" "1600000000" } }"#).unwrap();
        assert_eq!((app.released, app.metacritic, app.reviews), (Some(1_600_000_000), None, (0, 0)));
    }

    #[test]
    fn parses_what_the_library_filters_look_at() {
        let text = r#""appinfo" { "common" { "name" "Game" "type" "Game" "store_tags" { "0" "492" "1" "19" } "genres" { "0" "23" }
            "category" { "category_2" "1" "category_62" "1" }
            "supported_languages" { "english" { "supported" "true" "full_audio" "true" } "French" { "supported" "true" } }
            "steam_deck_compatibility" { "category" "3" "steamos_compatibility" "2" } } }"#;
        let app = super::parse_app(1, text).unwrap();
        assert_eq!((app.tags, app.genres, app.categories), (vec![492, 19], vec![23], vec![2, 62]));
        assert_eq!(app.languages, ["english", "french"]);
        assert_eq!((app.deck, app.steam_os), (3, 2));
    }

    #[test]
    fn parses_launch_betakey() {
        let text = r#""appinfo" { "appid" "1281930" "common" { "name" "tModLoader" "type" "Game" }
            "config" { "launch" {
                "0" { "executable" "tModLoader.exe" "config" { "betakey" "1.3-legacy" "oslist" "windows" } }
                "3" { "executable" "start-tModLoader.bat" "config" { "oslist" "windows" } }
                "5" { "executable" "start-tModLoader.sh" "config" { "oslist" "linux" } }
            } } }"#;
        let app = super::parse_app(1281930, text).unwrap();
        assert_eq!(app.launch.len(), 3);
        assert_eq!(app.launch[0].executable, "tModLoader.exe");
        assert_eq!(app.launch[0].beta_key, "1.3-legacy");
        assert_eq!(app.launch[1].executable, "start-tModLoader.bat");
        assert_eq!(app.launch[1].beta_key, "");
        assert_eq!(app.launch[2].executable, "start-tModLoader.sh");
        assert_eq!(app.launch[2].beta_key, "");
    }

    #[test]
    fn reads_the_linux_runtime_of_the_default_branch() {
        let newer = |mappings: &str| {
            let text = format!(r#""appinfo" {{ "common" {{ "name" "Game" "type" "Game" }} "config" {{ {mappings} }} }}"#);
            super::parse_app(1, &text).unwrap().newer_linux_runtime
        };
        assert!(!newer(""));
        assert!(!newer(r#""app_mappings" { "0" { "platform" "linux" "tool" "SteamLinuxRuntime_scout" } }"#));
        // Aseprite: only its "devel" branch.
        assert!(!newer(r#""app_mappings" { "0" { "branch" "devel" "platform" "linux" "tool" "SteamLinuxRuntime_4" } }"#));
        // tModLoader: scout for the old branches, sniper by default.
        assert!(newer(r#""app_mappings" { "1" { "branch" "1.3-legacy" "platform" "linux" "tool" "SteamLinuxRuntime_scout" } "3" { "platform" "linux" "tool" "SteamLinuxRuntime_sniper" } }"#));
    }

    #[test]
    fn some_games_do_not_share_screenshots() {
        let closed = |line: &str| super::parse_app(1, &format!(r#""appinfo" {{ "common" {{ "name" "Game" "type" "Game" {line} }} }}"#)).unwrap().no_media_upload;
        let flag = |value: &str| closed(&format!(r#""disable_user_media_upload" "{value}""#));
        // All three forms are in use.
        assert_eq!([flag("1"), flag("0"), flag(""), closed("")], [true, false, false, false]);
    }

    #[test]
    fn parses_depot_realm() {
        let text = r#""appinfo" { "appid" "431960" "common" { "name" "Wallpaper Engine" "type" "Application" }
            "depots" {
                "431961" { "config" { "oslist" "windows" } "manifests" { "public" { "gid" "5060075082323178717" "size" "826555680" } } }
                "431966" { "config" { "realm" "steamchina" } "manifests" { "public" { "gid" "5369633619945201395" "size" "8190813" } } }
                "431967" { "config" { "realm" "steamglobal" } "manifests" { "public" { "gid" "12345" "size" "100" } } }
            } }"#;
        let app = super::parse_app(431960, text).unwrap();
        let d = |id: u32| app.depots.iter().find(|d| d.id == id).unwrap();
        assert_eq!(d(431961).realm, "");
        assert!(d(431961).is_global_realm());
        assert_eq!(d(431966).realm, "steamchina");
        assert!(!d(431966).is_global_realm());
        assert_eq!(d(431967).realm, "steamglobal");
        assert!(d(431967).is_global_realm());
    }

    #[test]
    fn a_tool_keeps_its_borrowed_depot_and_a_game_names_the_shared_one() {
        let text = |id: u32, kind: &str, depot: &str| format!(r#""appinfo" {{ "appid" "{id}" "common" {{ "name" "X" "type" "{kind}" }} "depots" {{ {depot} }} }}"#);
        let borrowed = r#""4862111" { "manifests" { "public" { "gid" "917133174890760973" "size" "65657608" } } "depotfromapp" "4862110" }"#;
        let depot = |id, text: &str| super::parse_app(id, text).unwrap().depots.remove(0);
        let d = depot(1493710, &text(1493710, "Tool", borrowed));
        assert_eq!((d.id, d.shared_install, d.from_app), (4862111, false, Some(4862110)));
        assert!(depot(10, &text(10, "Game", borrowed)).shared_install);
        let shared = r#""228988" { "config" { "oslist" "windows" } "depotfromapp" "228980" "sharedinstall" "1" }"#;
        let d = depot(10, &text(10, "Game", shared));
        assert_eq!((d.id, d.shared_install, d.from_app, d.manifests.len()), (228988, true, Some(228980), 0));
    }

    #[test]
    fn parses_cloud_root_overrides_and_linux_rules() {
        let text = r#""appinfo" { "appid" "367520" "common" { "name" "Hollow Knight" "type" "Game" }
            "ufs" {
                "quota" "10000000"
                "maxnumfiles" "100"
                "savefiles" {
                    "0" { "root" "WinAppDataLocalLow" "path" "Team Cherry/Hollow Knight" "pattern" "*.dat" }
                    "1" { "root" "LinuxXdgConfigHome" "path" "extra" "pattern" "*.sav" "platforms" { "1" "Linux" } }
                }
                "rootoverrides" {
                    "0" {
                        "root" "WinAppDataLocalLow"
                        "os" "Linux"
                        "oscompare" "="
                        "useinstead" "LinuxXdgConfigHome"
                        "pathtransforms" {
                            "0" { "find" "Team Cherry/Hollow Knight" "replace" "unity3d/Team Cherry/Hollow Knight" }
                        }
                    }
                }
            } }"#;
        let app = super::parse_app(367520, text).unwrap();
        let cloud = app.cloud.unwrap();
        assert_eq!(cloud.quota, 10_000_000);
        assert_eq!(cloud.root_overrides.len(), 1);
        assert_eq!(cloud.root_overrides[0].root, "WinAppDataLocalLow");
        assert_eq!(cloud.root_overrides[0].os, "Linux");
        assert_eq!(cloud.root_overrides[0].use_instead, "LinuxXdgConfigHome");
        assert_eq!(cloud.root_overrides[0].path_transforms[0].find, "Team Cherry/Hollow Knight");
        assert_eq!(cloud.root_overrides[0].path_transforms[0].replace, "unity3d/Team Cherry/Hollow Knight");
        if cfg!(target_os = "linux") {
            assert_eq!(cloud.save_files.len(), 2);
        } else {
            assert_eq!(cloud.save_files.len(), 1);
        }
    }
}

#[cfg(test)]
mod cache_tests {
    use super::*;

    fn app(id: AppId) -> OwnedApp {
        OwnedApp { app_id: id, kind: "game".into(), ..Default::default() }
    }

    fn license(package_id: u32, created_at: Option<u64>) -> License {
        License { package_id, access_token: 0, created_at, own: true, subscription: None }
    }

    #[test]
    fn only_what_was_free_or_came_with_a_subscription_can_be_given_up() {
        use model::Removal::{Free, No, Subscription};
        // 480 comes with package 0, 440 with a free package, 730 with a free and a
        // bought one, 620 was bought, 570 is lent, 1000 came with the subscription 90.
        let packages = BTreeMap::from([(EVERYONE, vec![480, 440]), (10, vec![440, 730]), (11, vec![730, 620]), (12, vec![570]), (20, vec![1000]), (21, vec![90, 91])]);
        let free = BTreeSet::from([10, 12]);
        let lent = License { own: false, ..license(12, None) };
        let licenses = [license(EVERYONE, None), license(10, None), license(11, None), lent, License { subscription: Some(21), ..license(20, None) }, license(21, None)];
        let all = removals(&licenses, &packages, &free);
        let of = |app: AppId| all.get(&app).copied().unwrap_or_default();
        assert_eq!([480, 440, 730, 620, 570].map(of), [No, Free, No, No, No]);
        assert_eq!([1000, 90, 5].map(of), [Subscription(90), No, No]);
        // Steam didn't describe one more package: 440 may have been bought with it.
        let more: Vec<License> = licenses.into_iter().chain([license(77, None)]).collect();
        assert!(removals(&more, &packages, &free).is_empty());
    }

    #[test]
    fn only_new_or_changed_things_are_fetched() {
        let mut cache = Cache {
            packages: BTreeMap::from([(1, vec![10, 11]), (2, vec![20]), (3, vec![30])]),
            apps: vec![app(10), app(11), app(20), app(30)],
            others: BTreeSet::from([12]),
            ..Default::default()
        };
        cache.packages.get_mut(&1).unwrap().push(12);
        // Package 3 refunded, package 4 new, package 2 changed.
        let licenses = [license(1, None), license(2, None), license(4, None)];
        let stale = stale_packages(&mut cache, &licenses, &HashSet::from([2]));
        assert_eq!(stale, vec![license(2, None), license(4, None)]);
        assert!(!cache.packages.contains_key(&3));
        // Package 2 now also has 21; package 4 brings 40.
        cache.packages.insert(2, vec![20, 21]);
        cache.packages.insert(4, vec![40]);
        // App 11 changed upstream; app 99 changed but isn't ours.
        let fetch = apps_to_fetch(&mut cache, &HashSet::from([11, 99]));
        assert_eq!(fetch, vec![11, 21, 40]);
        let kept: Vec<AppId> = cache.apps.iter().map(|a| a.app_id).collect();
        assert_eq!(kept, vec![10, 20], "30 is gone with its package, 11 is fetched again");
        assert_eq!(cache.others, BTreeSet::from([12]));
    }

    #[test]
    fn apps_that_failed_to_download_are_asked_for_again() {
        let mut cache = Cache { packages: BTreeMap::from([(1, vec![10, 11, 12, 13])]), ..Default::default() };
        let config = OwnedApp { kind: "config".into(), ..app(11) };
        // 10 is a game, 11 isn't shown, 12 has no info, 13's download failed.
        store_apps(&mut cache, vec![10, 11, 12, 13], vec![app(10), config], &[13]);
        assert_eq!(cache.apps.iter().map(|a| a.app_id).collect::<Vec<_>>(), vec![10]);
        assert_eq!(cache.others, BTreeSet::from([11, 12]));
        assert_eq!(apps_to_fetch(&mut cache, &HashSet::new()), vec![13]);
    }

    #[test]
    fn nothing_changed_fetches_nothing() {
        let mut cache = Cache { packages: BTreeMap::from([(1, vec![10])]), apps: vec![app(10)], ..Default::default() };
        assert!(stale_packages(&mut cache, &[license(1, None)], &HashSet::new()).is_empty());
        assert!(apps_to_fetch(&mut cache, &HashSet::new()).is_empty());
        assert_eq!(cache.apps.len(), 1);
    }

    #[test]
    fn only_what_every_account_has_is_told_apart() {
        // Spacewar (480) and a demo (219) come with package 0 only. Counter-Strike 2
        // (730) is in it too, but also in a package of this account.
        let packages = BTreeMap::from([(EVERYONE, vec![480, 219, 730]), (54029, vec![730]), (412454, vec![1174180])]);
        let licenses = [license(EVERYONE, None), license(54029, None), license(412454, None)];
        assert_eq!(everyone_only(&licenses, &packages), HashSet::from([480, 219]));
        // Steam didn't answer about a fourth one: it may hold any of them.
        let more: Vec<License> = licenses.into_iter().chain([license(77, None)]).collect();
        assert!(everyone_only(&more, &packages).is_empty());
        // An empty package is an answer.
        let packages: BTreeMap<_, _> = packages.into_iter().chain([(77, vec![])]).collect();
        assert_eq!(everyone_only(&more, &packages).len(), 2);
    }

    #[test]
    fn license_times_reach_apps_and_newest_duplicate_wins() {
        let licenses = [
            license(1, Some(100)),
            license(2, Some(300)),
            license(3, Some(200)),
            license(4, None),
            license(5, Some(0)),
            license(99, Some(999)),
        ];
        let packages = BTreeMap::from([(1, vec![10, 11]), (2, vec![10]), (4, vec![12]), (5, vec![13])]);

        let times = app_acquisition_times(&licenses, &packages);
        assert_eq!(times.get(&10), Some(&300), "the newer package wins for a duplicate app");
        assert_eq!(times.get(&11), Some(&100));
        assert!(!times.contains_key(&12), "a missing license time is not an acquisition");
        assert!(!times.contains_key(&13), "a zero license time is not an acquisition");
        assert!(!times.contains_key(&99), "a license without package contents contributes nothing");

        let mut apps = vec![app(10), app(11), app(12), app(20)];
        annotate_acquired(&mut apps, &times);
        assert_eq!(apps[0].acquired_at, Some(300));
        assert_eq!(apps[1].acquired_at, Some(100));
        assert_eq!(apps[2].acquired_at, None);
        assert_eq!(apps[3].acquired_at, None);
    }

    #[test]
    fn the_tracks_of_a_soundtrack_come_in_the_order_of_the_discs() {
        let app = parse_app(1606200, r#""appinfo" { "common" { "name" "Songs" "type" "Music" } "depots" {
            "1606201" { "manifests" { "public" "11" } }
            "1606202" { "config" { "highqualityaudio" "1" } "manifests" { "public" "12" } }
        } "albummetadata" {
            "cdn_assets" { "album_cover" "b8cc3cb49c5979e86781e2d9449a7d5d74db397d" "album_additional_images" { "0" { "image" "013e5d64722d448370887dd710af9c257f9bcebe" } "1" { "image" "../x" } } }
            "metadata" { "artist" { "english" "" "schinese" "Eamon" } }
            "tracks" {
                "0" { "discnumber" "2" "tracknumber" "1" "originalname" "Coda" "m" "0" "s" "46" }
                "1" { "discnumber" "1" "tracknumber" "2" "originalname" "Salt &amp; Snow" "m" "3" "s" "5" }
                "2" { "tracknumber" "1" "originalname" "Overture" "m" "1" "s" "55" }
            }
        } }"#).unwrap();
        assert_eq!(app.depots.iter().map(|d| (d.id, d.high_quality)).collect::<Vec<_>>(), [(1606201, false), (1606202, true)]);
        let album = app.album.unwrap();
        assert_eq!((album.artist.as_str(), album.pictures.len(), album.cover.is_some()), ("Eamon", 1, true));
        assert_eq!(album.tracks.iter().map(|t| (t.disc, t.number, t.name.as_str(), t.seconds)).collect::<Vec<_>>(), [(1, 1, "Overture", 115), (1, 2, "Salt & Snow", 185), (2, 1, "Coda", 46)]);
    }

    #[test]
    fn the_agreements_of_an_app_are_listed_without_those_of_the_workshop() {
        let app = parse_app(431960, r#""appinfo" { "common" { "name" "x" "eulas" {
            "0" { "id" "431960_eula_0" "name" "EULA" "url" "https://store.steampowered.com//eula/431960_eula_0" "version" "3" "workshop" "1" "required" "0" }
            "1" { "id" "431960_eula_1" "url" "http://store.steampowered.com/eula/431960_eula_1" "allowed_countries" "US CA" }
            "2" { "id" "431960_eula_2" "url" "http://store.steampowered.com/eula/431960_eula_2" "version" "2" "countries" "JP,FR" "required" "1" }
        } } }"#).unwrap();
        let read: Vec<_> = app.agreements.iter().map(|a| (a.id.as_str(), a.version, a.countries.join("+"))).collect();
        assert_eq!(read, [("431960_eula_1", 0, "US+CA".to_owned()), ("431960_eula_2", 2, "JP+FR".to_owned())]);
    }

    #[test]
    fn the_product_key_of_an_app_is_described() {
        let key = |extended: &str| parse_app(9050, &format!(r#""appinfo" {{ "common" {{ "name" "x" "oslist" "windows" }} "extended" {{ {extended} }} }}"#)).unwrap().cd_key;
        assert_eq!(key(r#""ShowCDKeyInMenu" "1" "SupportsCDKeyCopyToClipboard" "1""#), Some(model::CdKey { menu: true, start: false, copy: true, of: None, system: 0 }));
        assert_eq!(key(r#""showcdkeyonlaunch" "1""#), Some(model::CdKey { start: true, ..Default::default() }));
        assert_eq!(key(r#""legacykeyregistrationmethod" "registry" "legacykeyfromapp" "17330""#), Some(model::CdKey { menu: false, start: false, copy: false, of: Some(17330), system: 0 }));
        assert_eq!(key(r#""ShowCDKeyInMenu" "0" "developer" "x""#), None);
    }

    #[test]
    fn validates_pics_http_host_and_verifies_appinfo_sha1() {
        use flate2::Compression;
        use flate2::write::GzEncoder;
        use std::io::Write;

        assert!(is_valid_http_host("clientconfig.akamai.steamstatic.com"));
        assert!(is_valid_http_host("steamcache.local:8443"));
        assert!(is_valid_http_host("127.0.0.1:443"));
        assert!(!is_valid_http_host(""));
        assert!(!is_valid_http_host("evil.com/../../etc"));
        assert!(!is_valid_http_host("user:pass@evil.com"));
        assert!(!is_valid_http_host("evil.com?query=1"));
        assert!(!is_valid_http_host("evil.com#frag"));
        assert!(!is_valid_http_host("evil..com"));
        assert!(!is_valid_http_host("evil.com:0"));
        assert!(!is_valid_http_host("evil.com:99999"));
        assert!(!is_valid_http_host("evil.com:80:80"));

        let vdf_body = b"\"appinfo\"\n{\n\t\"appid\"\t\"440\"\n}\n";
        let mut with_nul = vdf_body.to_vec();
        with_nul.push(0);

        let mut enc = GzEncoder::new(Vec::new(), Compression::default());
        enc.write_all(&with_nul).unwrap();
        let gz_bytes = enc.finish().unwrap();

        // Valve PICS sha = 20-byte SHA-1 of uncompressed VDF without trailing NUL.
        let pics_sha: [u8; 20] = Sha1::digest(vdf_body).into();
        let gz_sha: [u8; 20] = Sha1::digest(&gz_bytes).into();

        let decoded = decode_and_verify_pics(&gz_bytes, &pics_sha).expect("valid Valve PICS .txt.gz should verify");
        assert_eq!(decoded.trim_end_matches('\0').as_bytes(), vdf_body);

        let decoded_gz_sha = decode_and_verify_pics(&gz_bytes, &gz_sha).expect("direct .txt.gz SHA-1 should also verify");
        assert_eq!(decoded_gz_sha.trim_end_matches('\0').as_bytes(), vdf_body);

        // Empty, short, or mismatched SHA-1 MUST be rejected.
        assert!(decode_and_verify_pics(&gz_bytes, &[]).is_none());
        assert!(decode_and_verify_pics(&gz_bytes, &pics_sha[..19]).is_none());
        let mut wrong_sha = pics_sha;
        wrong_sha[0] ^= 0x55;
        assert!(decode_and_verify_pics(&gz_bytes, &wrong_sha).is_none());

        // Tampered .txt.gz MUST be rejected.
        let mut tampered_enc = GzEncoder::new(Vec::new(), Compression::default());
        tampered_enc.write_all(b"\"appinfo\"\n{\n\t\"appid\"\t\"666\"\n}\n\0").unwrap();
        let tampered_gz = tampered_enc.finish().unwrap();
        assert!(decode_and_verify_pics(&tampered_gz, &pics_sha).is_none());

        // `fetch_http` rejects invalid host or non-20-byte sha before touching the network.
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        rt.block_on(async {
            let client = reqwest::Client::new();
            assert!(fetch_http(&client, "evil.com/escape", 440, &pics_sha).await.is_none());
            assert!(fetch_http(&client, "127.0.0.1:1", 440, &[]).await.is_none());
        });
    }
}
