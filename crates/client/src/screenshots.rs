//! Your screenshots: the ones on this computer, in Steam's folders or
//! Aurora's own, and the ones on your profile. Uploading and deleting too.
//!
//! An upload does what Steam's client does: the picture and its small copy go
//! into the Steam Cloud of the app for screenshots, then `ClientUCMAddScreenshot`
//! puts them on the profile.
//!
//! What is learned about a screenshot belongs into Steam's list, which can only
//! be written while Steam's client is closed (see [`local::screenshots`]). Until
//! then Aurora keeps it in a file of its own. For a picture in Aurora's folder,
//! which Steam doesn't list, it stays there.

use crate::hub::FileEntry;
use local::screenshots::{self as disk, Change, Note, Shot, Visibility};
use model::{AppId, SteamId};
use net::Connection;
use proto::*;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// Steam's own app for screenshots.
const APP: AppId = 760;
const PER_PAGE: u32 = 50;
/// EUCMFilePrivacyState with every kind of visibility: also what only you see.
const ANY_PRIVACY: u32 = 2 | 4 | 8 | 16;
const FILE_NOT_FOUND: i32 = 9;

/// Steam's limit for the caption of a screenshot.
pub const CAPTION_MAX: usize = 140;

// Three messages of Steam's `steammessages_clientserver_ucm.proto`, with the
// fields that are used.
#[derive(Clone, PartialEq, prost::Message)]
struct AddScreenshot {
    #[prost(uint32, optional, tag = "1")]
    appid: Option<u32>,
    #[prost(string, optional, tag = "2")]
    filename: Option<String>,
    #[prost(string, optional, tag = "3")]
    thumbname: Option<String>,
    #[prost(fixed32, optional, tag = "4")]
    rtime32_created: Option<u32>,
    #[prost(uint32, optional, tag = "5")]
    width: Option<u32>,
    #[prost(uint32, optional, tag = "6")]
    height: Option<u32>,
    #[prost(uint32, optional, tag = "7")]
    permissions: Option<u32>,
    #[prost(string, optional, tag = "8")]
    caption: Option<String>,
    #[prost(bool, optional, tag = "12")]
    spoiler_tag: Option<bool>,
}

/// The answer to both. A missing result is a failure.
#[derive(Clone, PartialEq, prost::Message)]
struct Answer {
    #[prost(int32, optional, tag = "1", default = "2")]
    eresult: Option<i32>,
    #[prost(fixed64, optional, tag = "2")]
    screenshotid: Option<u64>,
    #[prost(uint64, optional, tag = "3")]
    publishedfileid: Option<u64>,
}

#[derive(Clone, PartialEq, prost::Message)]
struct DeleteScreenshot {
    #[prost(fixed64, optional, tag = "1")]
    screenshotid: Option<u64>,
}

/// A screenshot on your profile.
#[derive(Debug, Clone, Default)]
pub struct Online {
    pub file: FileEntry,
    /// Its name in the cloud for screenshots, see [`cloud_name`].
    pub name: String,
    /// Steam's handle of the picture, which [`Note::handle`] has too.
    pub handle: u64,
    /// The name of a game that isn't from Steam.
    pub shortcut: Option<String>,
    pub visibility: Visibility,
    /// Reactions by their number, and how many of each.
    pub reactions: Vec<(u32, u32)>,
}

impl Online {
    /// Whether it is this picture of this computer: by the numbers that were
    /// written down, or by its name, when the answer to the upload got lost.
    pub fn is(&self, shot: &Shot) -> bool {
        shot.note.published == Some(self.file.id) || shot.note.handle == Some(self.handle) || self.name == cloud_name(shot)
    }
}

/// A picture in the cloud for screenshots: "440/screenshots/20261108142500_1.jpg".
pub fn cloud_name(shot: &Shot) -> String {
    format!("{}/screenshots/{}", shot.game, shot.name)
}

#[derive(Debug, Clone, Default)]
pub struct Page {
    /// How many there are in all.
    pub total: u64,
    pub items: Vec<Online>,
    /// The Steam games with screenshots on your profile.
    pub games: Vec<(AppId, String)>,
}

/// What to ask Steam, as [`crate::Command::Screenshots`]. The answer is an
/// [`crate::Event::Screenshots`].
#[derive(Debug, Clone)]
pub enum Request {
    /// The screenshots on this computer.
    Local { steam_root: PathBuf },
    /// A page (from 1) of the screenshots on your profile, the newest first.
    List { game: Option<AppId>, page: u32 },
    /// How full your cloud for screenshots is.
    Space,
    /// Put a screenshot on your profile. Everything that `note` allows sees it.
    Upload { steam_root: PathBuf, shot: Box<Shot>, note: Note },
    /// Take a screenshot off your profile if one of its numbers there is given,
    /// and then off this computer if `shot` is given. It can't be undone.
    Delete { steam_root: PathBuf, published: Option<u64>, handle: Option<u64>, shot: Option<Box<Shot>> },
}

#[derive(Debug, Clone)]
pub enum Response {
    /// The newest first.
    Local(Vec<Shot>),
    List { game: Option<AppId>, page: u32, result: Result<Page, String> },
    /// Bytes.
    Space { used: u64, total: u64 },
    Uploaded { path: PathBuf, result: Result<(), String> },
    Deleted { published: Option<u64>, path: Option<PathBuf>, result: Result<(), String> },
}

/// One line, at most as long as Steam allows.
pub fn clean_caption(text: &str) -> String {
    text.replace(['\r', '\n'], " ").trim().chars().take(CAPTION_MAX).collect()
}

// ---------- on this computer ----------

/// What waits for Steam's list, or has no other place, by the path of the picture.
type Kept = BTreeMap<String, Change>;

/// The file is read, changed and written in one go.
static KEPT: Mutex<()> = Mutex::new(());

fn kept_file() -> PathBuf {
    crate::store::config_dir().join("screenshots.json")
}

fn load_kept() -> Kept {
    let Ok(text) = std::fs::read(kept_file()) else { return Kept::new() };
    serde_json::from_slice(&text).inspect_err(|e| tracing::warn!("screenshots.json: {e}")).unwrap_or_default()
}

fn save_kept(kept: &Kept) -> Result<(), String> {
    let text = serde_json::to_vec_pretty(kept).map_err(|e| e.to_string())?;
    crate::store::write_private(&kept_file(), &text).map_err(|e| e.to_string())
}

/// Aurora's own folder, for the time without a Steam folder.
fn own_folder() -> PathBuf {
    crate::store::config_dir().join("screenshots")
}

/// Bring what waits for this account into Steam's list. What can't be written
/// goes on waiting.
fn settle(root: &Path, account: u32, kept: &mut Kept) {
    let ours: Vec<_> = kept.iter().filter_map(|(path, c)| Some((path.clone(), disk::place(root, account, Path::new(path))?, c.clone()))).collect();
    let changes = ours.iter().filter(|(path, _, c)| *c == Change::Deleted || Path::new(path).is_file()).map(|(_, place, c)| (place.clone(), c.clone())).collect();
    match disk::write(root, account, &changes) {
        Ok(()) => ours.iter().for_each(|(path, ..)| _ = kept.remove(path)),
        Err(e) => tracing::warn!("Steam's list of screenshots: {e}"),
    }
}

/// Write down what is new about a picture: in Steam's list if its client is
/// closed, or else for later.
fn keep(root: &Path, account: u32, path: &Path, change: Change, closed: bool) -> Result<(), String> {
    let key = path.to_str().ok_or("the name of the file isn't text")?.to_string();
    let _one = KEPT.lock().unwrap_or_else(|e| e.into_inner());
    let mut kept = load_kept();
    if change == Change::Deleted && disk::place(root, account, path).is_none() {
        kept.remove(&key);
    } else {
        kept.insert(key, change);
    }
    if closed {
        settle(root, account, &mut kept);
    }
    save_kept(&kept)
}

/// The change that makes `note` what is known about a picture.
fn noted(root: &Path, account: u32, shot: &Shot, note: Note, (width, height): (u32, u32)) -> Change {
    let was = disk::place(root, account, &shot.path).map(|place| disk::note(root, account, &place)).unwrap_or_default();
    Change::Note { was, note, created: shot.created, width, height }
}

/// Every screenshot of an account on this computer, the newest first.
fn shots(root: &Path, account: u32, closed: bool) -> Vec<Shot> {
    let _one = KEPT.lock().unwrap_or_else(|e| e.into_inner());
    let mut kept = load_kept();
    if closed && !kept.is_empty() {
        let before = kept.len();
        settle(root, account, &mut kept);
        if kept.len() != before
            && let Err(e) = save_kept(&kept)
        {
            tracing::warn!("screenshots.json: {e}");
        }
    }
    let mut out = if root.as_os_str().is_empty() || account == 0 { Vec::new() } else { disk::list(root, account) };
    out.extend(disk::list_in(&own_folder()));
    for shot in &mut out {
        if let Some(Change::Note { was, note, .. }) = shot.path.to_str().and_then(|p| kept.get(p)) {
            shot.note = note.over(was, &shot.note);
        }
    }
    out.sort_by(|a, b| b.created.cmp(&a.created).then_with(|| b.name.cmp(&a.name)));
    out
}

/// Whether this picture is in one of the two folders, as itself.
fn is_ours(root: &Path, account: u32, shot: &Shot) -> bool {
    let own = shot.path == own_folder().join(shot.game.to_string()).join(&shot.name) && Path::new(&shot.name).components().count() == 1;
    (own || disk::place(root, account, &shot.path) == Some((shot.game, shot.name.clone()))) && std::fs::symlink_metadata(&shot.path).is_ok_and(|m| m.is_file())
}

/// A picture that was just taken gets its entry in Steam's list, so that Steam
/// shows it too. Without a Steam folder there is no list. Nor is there a place
/// in it for a game that isn't from Steam: the number that Steam gives such a
/// game isn't known here.
pub(crate) fn added(root: &Path, account: u32, path: &Path, size: (u32, u32)) {
    enter(root, account, path, size, steam_closed());
}

fn enter(root: &Path, account: u32, path: &Path, (width, height): (u32, u32), closed: bool) {
    let game = disk::place(root, account, path).and_then(|(game, _)| Shot { game, ..Default::default() }.app());
    if game.is_none() {
        return;
    }
    let created = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    if let Err(e) = keep(root, account, path, Change::New { created, width, height }, closed) {
        tracing::warn!("a new screenshot has no entry in Steam's list: {e}");
    }
}

/// Delete a picture from this computer, and its entry in Steam's list. What is
/// on the profile stays there; true when there is a copy.
pub fn delete_picture(steam_root: &Path, me: SteamId, path: &Path) -> Result<bool, String> {
    delete_here(steam_root, model::account_id(me), path, steam_closed)
}

fn delete_here(root: &Path, account: u32, path: &Path, closed: Closed) -> Result<bool, String> {
    let uploaded = shots(root, account, false).iter().any(|s| s.path == path && s.uploaded());
    crate::ingame::delete_screenshot(path)?;
    keep(root, account, path, Change::Deleted, closed())?;
    Ok(uploaded)
}

/// Whether nothing of Steam runs, asked at the moment of writing.
type Closed = fn() -> bool;

fn steam_closed() -> bool {
    !crate::launch::steam_or_host_running()
}

fn delete_file(root: &Path, account: u32, shot: &Shot, closed: Closed) -> Result<(), String> {
    if !is_ours(root, account, shot) {
        return Err("The picture isn't in the folder for screenshots any more.".into());
    }
    crate::ingame::delete_screenshot(&shot.path)?;
    keep(root, account, &shot.path, Change::Deleted, closed())
}

// ---------- on Steam ----------

fn online(d: &PublishedFileDetails) -> Online {
    Online {
        file: crate::hub::entry(d),
        name: d.filename().to_string(),
        handle: d.hcontent_file(),
        shortcut: d.shortcutname.clone().filter(|n| !n.is_empty()),
        visibility: Visibility::from_published(d.visibility()),
        reactions: d.reactions.iter().map(|r| (r.reactionid(), r.count())).collect(),
    }
}

fn list_request(me: SteamId, game: Option<AppId>, page: u32) -> CPublishedFileGetUserFilesRequest {
    CPublishedFileGetUserFilesRequest {
        steamid: Some(me),
        appid: game,
        page: Some(page.max(1)),
        numperpage: Some(PER_PAGE),
        sortmethod: Some("newestfirst".into()),
        privacy: Some(ANY_PRIVACY),
        // EPublishedFileInfoMatchingFileType: screenshots.
        filetype: Some(4),
        return_apps: Some(true),
        return_reactions: Some(true),
        ..Default::default()
    }
}

async fn online_list(conn: &Connection, me: SteamId, game: Option<AppId>, page: u32) -> Result<Page, String> {
    let r: CPublishedFileGetUserFilesResponse = conn.call("PublishedFile.GetUserFiles#1", &list_request(me, game, page)).await.map_err(|e| e.to_string())?;
    Ok(Page {
        total: r.total().into(),
        items: r.publishedfiledetails.iter().filter(|d| d.result() == 1).map(online).collect(),
        games: r.apps.iter().filter(|a| a.appid() != 0).map(|a| (a.appid(), a.name().to_string())).collect(),
    })
}

/// What an upload sends: the names in the cloud, the files, and the size of the picture.
struct Ready {
    files: Vec<(String, PathBuf, String)>,
    size: (u32, u32),
}

fn prepare(shot: &Shot) -> Result<Ready, String> {
    let size = image::ImageReader::open(&shot.path).and_then(|r| r.with_guessed_format()).map_err(|e| e.to_string())?.into_dimensions().map_err(|e| e.to_string())?;
    let small = match &shot.thumbnail {
        Some(path) => path.clone(),
        None => crate::ingame::save_thumbnail(&shot.path)?,
    };
    let (picture, thumbnail) = (cloud_name(shot), format!("{}/screenshots/thumbnails/{}", shot.game, shot.name));
    let file = |name: String, path: &Path| Ok::<_, String>((name, path.to_path_buf(), crate::cloud::checksum(path)?));
    Ok(Ready { files: vec![file(picture, &shot.path)?, file(thumbnail, &small)?], size })
}

fn add_message(shot: &Shot, note: &Note, ready: &Ready) -> Result<AddScreenshot, String> {
    // shortcut: Steam names other games by a number and a name of their own, which wasn't seen on the wire.
    let appid = shot.app().ok_or("Screenshots of games that aren't from Steam can't be uploaded.")?;
    Ok(AddScreenshot {
        appid: Some(appid),
        filename: Some(ready.files[0].0.clone()),
        thumbname: Some(ready.files[1].0.clone()),
        rtime32_created: Some(shot.created as u32),
        width: Some(ready.size.0),
        height: Some(ready.size.1),
        permissions: Some(note.visibility.ucm()),
        caption: Some(note.caption.clone()),
        spoiler_tag: Some(note.spoiler),
    })
}

fn refused(eresult: i32) -> String {
    net::Error::EResult(eresult, String::new()).to_string()
}

/// The copy of a picture on the profile, if it is one of the newest there.
async fn find(conn: &Connection, me: SteamId, shot: &Shot) -> Result<Option<Note>, String> {
    let page = online_list(conn, me, shot.app(), 1).await?;
    let there = page.items.into_iter().find(|o| o.is(shot));
    Ok(there.map(|o| Note { caption: o.file.description, spoiler: o.file.spoiler, visibility: o.visibility, published: Some(o.file.id), handle: Some(o.handle).filter(|h| *h != 0) }))
}

/// One upload at a time. Each looks on the profile first and once more when
/// Steam's answer doesn't arrive, so that no picture is published twice.
static UPLOAD: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

async fn upload(conn: &Connection, cell: u32, root: PathBuf, me: SteamId, shot: Shot, mut note: Note, closed: Closed) -> Result<(), String> {
    let _one = UPLOAD.lock().await;
    let account = model::account_id(me);
    if !is_ours(&root, account, &shot) {
        return Err("The picture isn't in the folder for screenshots any more.".into());
    }
    note.caption = clean_caption(&note.caption);
    let picture = shot.clone();
    let ready = tokio::task::spawn_blocking(move || prepare(&picture)).await.map_err(|e| e.to_string())??;
    let message = add_message(&shot, &note, &ready)?;
    let mut result = Ok(());
    if let Some(there) = find(conn, me, &shot).await? {
        if (&there.caption, there.spoiler, there.visibility) != (&note.caption, note.spoiler, note.visibility) {
            result = Err("This screenshot is already on your profile. Its caption and visibility can be changed on its page.".into());
        }
        note = there;
    } else {
        crate::cloud::upload(conn, APP, cell, &ready.files).await?;
        let answer = conn.request(net::emsg::CLIENT_UCM_ADD_SCREENSHOT, &message).await.and_then(|p| p.body::<Answer>());
        match answer {
            Ok(a) if a.eresult() != 1 => return Err(refused(a.eresult())),
            Ok(a) => (note.published, note.handle) = (a.publishedfileid.filter(|id| *id != 0), a.screenshotid.filter(|id| *id != 0 && *id != u64::MAX)),
            Err(e) => note = find(conn, me, &shot).await.ok().flatten().ok_or_else(|| e.to_string())?,
        }
    }
    // It is on the profile now, also when that can't be written down here.
    let kept = tokio::task::spawn_blocking(move || keep(&root, account, &shot.path, noted(&root, account, &shot, note, ready.size), closed())).await;
    if let Err(e) = kept.map_err(|e| e.to_string()).and_then(|r| r) {
        tracing::warn!("an uploaded screenshot wasn't written down: {e}");
    }
    result
}

async fn delete_online(conn: &Connection, published: Option<u64>, handle: Option<u64>) -> Result<(), String> {
    if let Some(id) = published {
        let req = CPublishedFileDeleteRequest { publishedfileid: Some(id), ..Default::default() };
        return match conn.call::<_, CPublishedFileDeleteResponse>("PublishedFile.Delete#1", &req).await {
            // Deleted on the website before.
            Ok(_) | Err(net::Error::EResult(FILE_NOT_FOUND, _)) => Ok(()),
            Err(e) => Err(e.to_string()),
        };
    }
    let answer = conn.request(net::emsg::CLIENT_UCM_DELETE_SCREENSHOT, &DeleteScreenshot { screenshotid: handle }).await.map_err(|e| e.to_string())?;
    let answer: Answer = answer.body().map_err(|e| e.to_string())?;
    if matches!(answer.eresult(), 1 | FILE_NOT_FOUND) { Ok(()) } else { Err(refused(answer.eresult())) }
}

/// The profile first: as long as that fails, the picture stays on this computer.
async fn delete(conn: &Connection, root: PathBuf, account: u32, ids: (Option<u64>, Option<u64>), shot: Option<Shot>, closed: Closed) -> Result<(), String> {
    if ids.0.is_some() || ids.1.is_some() {
        delete_online(conn, ids.0, ids.1).await?;
    }
    let Some(shot) = shot else { return Ok(()) };
    let gone = move || {
        delete_file(&root, account, &shot, closed).inspect_err(|_| {
            let note = Note { published: None, handle: None, ..shot.note.clone() };
            let _ = keep(&root, account, &shot.path, noted(&root, account, &shot, note, (0, 0)), closed());
        })
    };
    tokio::task::spawn_blocking(gone).await.map_err(|e| e.to_string())?
}

/// Do what was asked and tell how it went.
pub(crate) async fn run(conn: Connection, me: SteamId, cell: u32, request: Request, out: impl Fn(Response)) {
    let account = model::account_id(me);
    match request {
        Request::Local { steam_root } => {
            let shots = tokio::task::spawn_blocking(move || shots(&steam_root, account, steam_closed())).await;
            out(Response::Local(shots.unwrap_or_default()));
        }
        Request::List { game, page } => out(Response::List { game, page, result: online_list(&conn, me, game, page).await }),
        Request::Space => {
            let req = CCloudClientGetAppQuotaUsageRequest { appid: Some(APP) };
            if let Ok(r) = conn.call::<_, CCloudClientGetAppQuotaUsageResponse>("Cloud.ClientGetAppQuotaUsage#1", &req).await {
                out(Response::Space { used: r.existing_bytes(), total: r.max_num_bytes() });
            }
        }
        Request::Upload { steam_root, shot, note } => {
            let path = shot.path.clone();
            let result = upload(&conn, cell, steam_root, me, *shot, note, steam_closed).await;
            out(Response::Uploaded { path, result: result.inspect_err(|e| tracing::warn!("upload of a screenshot: {e}")) });
        }
        Request::Delete { steam_root, published, handle, shot } => {
            let path = shot.as_ref().map(|s| s.path.clone());
            let result = delete(&conn, steam_root, account, (published, handle), shot.map(|s| *s), steam_closed).await;
            out(Response::Deleted { published, path, result: result.inspect_err(|e| tracing::warn!("deletion of a screenshot: {e}")) });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use net::Packet;
    use prost::Message;
    use std::sync::Arc;
    use tokio::sync::MutexGuard;

    const ME: SteamId = 76561197960265728 + ACCOUNT as u64;
    const ACCOUNT: u32 = 1234;
    const LIST: &str = "\"screenshots\"\n{\n\t\"440\"\n\t{\n\t\t\"0\"\n\t\t{\n\t\t\t\"filename\"\t\t\"440/screenshots/old.jpg\"\n\t\t\t\"caption\"\t\t\"Old\"\n\t\t\t\"hscreenshot\"\t\t\"77\"\n\t\t\t\"publishedfileid\"\t\t\"88\"\n\t\t\t\"unknown\"\t\t\"1\"\n\t\t}\n\t}\n}\n";
    const CLOSED: Closed = || true;
    const RUNNING: Closed = || false;

    /// A made-up Steam folder with two pictures. One test at a time: the file
    /// of Aurora is one for the whole program.
    struct Fake(PathBuf, #[allow(dead_code)] MutexGuard<'static, ()>);

    impl Fake {
        async fn new() -> Self {
            static ONE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
            let one = ONE.lock().await;
            let _ = std::fs::remove_dir_all(own_folder());
            let root = crate::store::config_dir().join("steam-of-the-screenshots");
            let _ = std::fs::remove_dir_all(&root);
            let dir = disk::folder(&root, ACCOUNT).join("440/screenshots");
            std::fs::create_dir_all(&dir).unwrap();
            for name in ["old.jpg", "new.jpg"] {
                image::RgbImage::from_pixel(640, 360, image::Rgb([90, 120, 30])).save(dir.join(name)).unwrap();
            }
            std::fs::write(disk::list_file(&root, ACCOUNT), LIST).unwrap();
            let fake = Self(root, one);
            save_kept(&load_kept().into_iter().filter(|(path, _)| !fake.is_own(path)).collect()).unwrap();
            fake
        }

        /// Other tests of the program take screenshots too.
        fn is_own(&self, path: &str) -> bool {
            [&self.0, &own_folder()].iter().any(|dir| Path::new(path).starts_with(dir))
        }

        /// How much waits for Steam's list.
        fn waiting(&self) -> usize {
            load_kept().keys().filter(|path| self.is_own(path)).count()
        }

        fn shot(&self, name: &str) -> Shot {
            shots(&self.0, ACCOUNT, false).into_iter().find(|s| s.name == name).unwrap()
        }

        fn list(&self) -> String {
            std::fs::read_to_string(disk::list_file(&self.0, ACCOUNT)).unwrap()
        }
    }

    impl Drop for Fake {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// Steam's side: it answers with `answer` and notes what it was asked.
    type Calls = Arc<Mutex<Vec<(String, Vec<u8>)>>>;

    fn steam(answer: impl Fn(&str) -> (i32, Vec<u8>) + Send + 'static) -> (Connection, Calls) {
        let (conn, mut sent) = Connection::loopback();
        conn.set_session(ME, 1);
        let calls = Calls::default();
        let (server, notes) = (conn.clone(), calls.clone());
        tokio::spawn(async move {
            while let Some(bytes) = sent.recv().await {
                let p = Packet::decode(&bytes).unwrap().unwrap();
                let name = match p.header.target_job_name() {
                    "" => net::emsg::name(p.emsg),
                    method => method.trim_end_matches("#1").to_string(),
                };
                let (code, body) = answer(&name);
                notes.lock().unwrap().push((name, p.body.to_vec()));
                let header = CMsgProtoBufHeader { jobid_target: p.header.jobid_source, eresult: Some(code), ..Default::default() };
                server.receive(Packet { header, body, ..p });
            }
        });
        (conn, calls)
    }

    /// A Steam that takes everything. The files have nowhere to go: it asks for no part of them.
    fn willing(name: &str) -> (i32, Vec<u8>) {
        let body = match name {
            "Cloud.BeginAppUploadBatch" => CCloudBeginAppUploadBatchResponse { batch_id: Some(3), ..Default::default() }.encode_to_vec(),
            "Cloud.ClientCommitFileUpload" => CCloudClientCommitFileUploadResponse { file_committed: Some(true) }.encode_to_vec(),
            "ClientUCMAddScreenshot" => Answer { eresult: Some(1), screenshotid: Some(66), publishedfileid: Some(55) }.encode_to_vec(),
            "ClientUCMDeleteScreenshot" => Answer { eresult: Some(1), ..Default::default() }.encode_to_vec(),
            _ => Vec::new(),
        };
        (1, body)
    }

    fn names(calls: &Calls) -> Vec<String> {
        calls.lock().unwrap().iter().map(|c| c.0.clone()).collect()
    }

    fn note(visibility: Visibility) -> Note {
        Note { caption: " Hi\nthere ".into(), spoiler: true, visibility, ..Default::default() }
    }

    #[tokio::test]
    async fn an_upload_sends_both_pictures_and_then_the_message() {
        let fake = Fake::new().await;
        let (conn, calls) = steam(willing);
        upload(&conn, 7, fake.0.clone(), ME, fake.shot("new.jpg"), note(Visibility::Friends), CLOSED).await.unwrap();
        let once = ["Cloud.ClientBeginFileUpload", "Cloud.ClientCommitFileUpload"];
        let expected = [&["PublishedFile.GetUserFiles", "Cloud.BeginAppUploadBatch"][..], &once, &once, &["Cloud.CompleteAppUploadBatchBlocking", "ClientUCMAddScreenshot"]].concat();
        assert_eq!(names(&calls), expected);
        let calls = calls.lock().unwrap();
        let begin = CCloudClientBeginFileUploadRequest::decode(&calls[2].1[..]).unwrap();
        assert_eq!((begin.appid(), begin.filename(), begin.cell_id()), (760, "440/screenshots/new.jpg", 7));
        assert!(begin.file_size() > 0);
        assert_eq!(CCloudClientBeginFileUploadRequest::decode(&calls[4].1[..]).unwrap().filename(), "440/screenshots/thumbnails/new.jpg");
        let add = AddScreenshot::decode(&calls[7].1[..]).unwrap();
        assert_eq!((add.appid(), add.width(), add.height(), add.permissions()), (440, 640, 360, 4), "friends in the numbers of this message");
        assert_eq!((add.caption(), add.spoiler_tag(), add.filename(), add.thumbname()), ("Hi there", true, "440/screenshots/new.jpg", "440/screenshots/thumbnails/new.jpg"));
        let shot = fake.shot("new.jpg");
        assert_eq!(shot.note, Note { caption: "Hi there".into(), spoiler: true, visibility: Visibility::Friends, published: Some(55), handle: Some(66) });
        assert_eq!(image::image_dimensions(shot.thumbnail.unwrap()).unwrap(), (200, 112), "made for the upload");
        assert!(fake.list().contains("\"publishedfileid\"\t\t\"55\"") && fake.waiting() == 0);
    }

    #[tokio::test]
    async fn a_refused_upload_changes_nothing() {
        let fake = Fake::new().await;
        let refuse = |name: &str| if name == "ClientUCMAddScreenshot" { (1, Vec::new()) } else { willing(name) };
        let error = upload(&steam(refuse).0, 0, fake.0.clone(), ME, fake.shot("new.jpg"), note(Visibility::Private), CLOSED).await;
        assert!(error.is_err(), "an empty answer is no success");
        let cloud = |name: &str| if name == "Cloud.ClientCommitFileUpload" { (1, Vec::new()) } else { willing(name) };
        let (conn, calls) = steam(cloud);
        assert!(upload(&conn, 0, fake.0.clone(), ME, fake.shot("new.jpg"), note(Visibility::Private), CLOSED).await.is_err());
        assert!(!names(&calls).contains(&"ClientUCMAddScreenshot".to_string()), "nothing is published without its files");
        assert!(!fake.shot("new.jpg").uploaded() && fake.list() == LIST);
        let own = Shot { game: 0x8000_0007, ..fake.shot("new.jpg") };
        assert!(add_message(&own, &note(Visibility::Private), &Ready { files: vec![Default::default(), Default::default()], size: (1, 1) }).is_err(), "a game that isn't from Steam");
        // A picture from elsewhere never leaves the computer.
        let mut other = fake.shot("new.jpg");
        other.path = fake.0.join("secret.jpg");
        std::fs::write(&other.path, b"x").unwrap();
        let (conn, calls) = steam(willing);
        assert!(upload(&conn, 0, fake.0.clone(), ME, other.clone(), note(Visibility::Private), CLOSED).await.is_err());
        assert!(names(&calls).is_empty());
        assert!(delete_file(&fake.0, ACCOUNT, &other, CLOSED).is_err() && other.path.is_file());
    }

    /// The profile with one picture, as Steam tells it.
    fn profile(name: &str, visibility: u32) -> Vec<u8> {
        let d = PublishedFileDetails {
            result: Some(1),
            publishedfileid: Some(55),
            hcontent_file: Some(66),
            consumer_appid: Some(440),
            filename: Some(name.into()),
            short_description: Some("Hi there".into()),
            spoiler_tag: Some(true),
            visibility: Some(visibility),
            ..Default::default()
        };
        CPublishedFileGetUserFilesResponse { total: Some(1), publishedfiledetails: vec![d], ..Default::default() }.encode_to_vec()
    }

    #[tokio::test]
    async fn a_lost_answer_publishes_nothing_twice() {
        let fake = Fake::new().await;
        let sent = |calls: &Calls| names(calls).iter().filter(|n| *n == "ClientUCMAddScreenshot").count();
        // Steam takes the picture, but its answer can't be read. The profile knows better.
        let taken = std::sync::atomic::AtomicBool::new(false);
        let (conn, calls) = steam(move |name| match name {
            "ClientUCMAddScreenshot" => {
                taken.store(true, std::sync::atomic::Ordering::Relaxed);
                (1, vec![0xff])
            }
            "PublishedFile.GetUserFiles" if taken.load(std::sync::atomic::Ordering::Relaxed) => (1, profile("440/screenshots/new.jpg", 1)),
            _ => willing(name),
        });
        upload(&conn, 0, fake.0.clone(), ME, fake.shot("new.jpg"), note(Visibility::Friends), CLOSED).await.unwrap();
        assert_eq!((sent(&calls), fake.shot("new.jpg").note.published), (1, Some(55)));

        // The profile doesn't have it yet: an error. The next try finds the picture there.
        std::fs::write(disk::list_file(&fake.0, ACCOUNT), LIST).unwrap();
        let (conn, calls) = steam(|name| if name == "ClientUCMAddScreenshot" { (1, vec![0xff]) } else { willing(name) });
        assert!(upload(&conn, 0, fake.0.clone(), ME, fake.shot("new.jpg"), note(Visibility::Friends), CLOSED).await.is_err());
        assert_eq!((sent(&calls), fake.shot("new.jpg").uploaded()), (1, false));
        let there = |visibility| steam(move |name| if name == "PublishedFile.GetUserFiles" { (1, profile("440/screenshots/new.jpg", visibility)) } else { willing(name) });
        let (conn, calls) = there(1);
        upload(&conn, 0, fake.0.clone(), ME, fake.shot("new.jpg"), note(Visibility::Friends), CLOSED).await.unwrap();
        assert_eq!((names(&calls).len(), fake.shot("new.jpg").note.handle), (1, Some(66)));

        // It is there for everybody, and was asked for oneself: that is no success.
        std::fs::write(disk::list_file(&fake.0, ACCOUNT), LIST).unwrap();
        let (conn, calls) = there(0);
        assert!(upload(&conn, 0, fake.0.clone(), ME, fake.shot("new.jpg"), note(Visibility::Private), CLOSED).await.is_err());
        assert_eq!((sent(&calls), fake.shot("new.jpg").note.visibility), (0, Visibility::Public), "and it is said as it is");
        // Another picture of the same game doesn't count.
        let (conn, _) = steam(|_| (1, profile("440/screenshots/other.jpg", 1)));
        assert_eq!(find(&conn, ME, &fake.shot("old.jpg")).await, Ok(None));
    }

    #[tokio::test]
    async fn steams_list_waits_until_its_client_is_closed() {
        let fake = Fake::new().await;
        upload(&steam(willing).0, 0, fake.0.clone(), ME, fake.shot("new.jpg"), note(Visibility::Public), RUNNING).await.unwrap();
        delete_file(&fake.0, ACCOUNT, &fake.shot("old.jpg"), RUNNING).unwrap();
        assert_eq!(fake.list(), LIST, "not touched while Steam runs");
        assert_eq!(fake.shot("new.jpg").note.published, Some(55), "Aurora knows it all the same");
        assert_eq!(shots(&fake.0, ACCOUNT, false).len(), 1);
        // Steam is closed the next time the list is read.
        assert_eq!(shots(&fake.0, ACCOUNT, true)[0].note.handle, Some(66));
        assert!(fake.list().contains("new.jpg") && !fake.list().contains("old.jpg"));
        assert_eq!(fake.waiting(), 0);
        // A list that can't be read stays as it is, and the change goes on waiting.
        std::fs::write(disk::list_file(&fake.0, ACCOUNT), "\"screenshots\" { \"").unwrap();
        delete_file(&fake.0, ACCOUNT, &fake.shot("new.jpg"), CLOSED).unwrap();
        assert_eq!((fake.list().as_str(), fake.waiting()), ("\"screenshots\" { \"", 1));
    }

    #[tokio::test]
    async fn a_new_picture_is_in_steams_list_too() {
        let fake = Fake::new().await;
        let new = fake.shot("new.jpg").path;
        enter(&fake.0, ACCOUNT, &new, (640, 360), false);
        assert_eq!((fake.list().as_str(), fake.waiting()), (LIST, 1), "later: Steam runs");
        shots(&fake.0, ACCOUNT, true);
        assert!(fake.list().contains("440/screenshots/new.jpg") && fake.list().contains("\"width\"\t\t\"640\"") && fake.waiting() == 0);
        assert!(!fake.shot("new.jpg").uploaded());
        // Steam entered it by itself while Aurora waited, and the player went on in Steam.
        let theirs = fake.list().replace("\"caption\"\t\t\"\"", "\"caption\"\t\t\"From Steam\"").replace("\"publishedfileid\"\t\t\"0\"", "\"publishedfileid\"\t\t\"990\"");
        enter(&fake.0, ACCOUNT, &new, (640, 360), false);
        std::fs::write(disk::list_file(&fake.0, ACCOUNT), &theirs).unwrap();
        assert_eq!(fake.shot("new.jpg").note.published, Some(990), "while Steam runs");
        shots(&fake.0, ACCOUNT, true);
        assert_eq!((fake.list(), fake.waiting()), (theirs, 0), "and after it was closed");
        // Steam has another number for a game that isn't its own.
        for game in ["0", "2147483655"] {
            let path = disk::folder(&fake.0, ACCOUNT).join(game).join("screenshots/a.jpg");
            enter(&fake.0, ACCOUNT, &path, (1, 1), true);
            assert!(fake.waiting() == 0 && !fake.list().contains(&format!("{game}/screenshots/a")));
        }
        // In Aurora's folder there is no list to be in.
        enter(&fake.0, ACCOUNT, &own_folder().join("440/a.jpg"), (1, 1), true);
        assert_eq!(fake.waiting(), 0);
    }

    #[tokio::test]
    async fn the_profile_comes_first_when_deleting() {
        let fake = Fake::new().await;
        let old = fake.shot("old.jpg");
        let ids = (old.note.published, old.note.handle);
        assert_eq!(ids, (Some(88), Some(77)));
        let (conn, _) = steam(|_| (2, Vec::new()));
        assert!(delete(&conn, fake.0.clone(), ACCOUNT, ids, Some(old.clone()), CLOSED).await.is_err());
        assert!(old.path.is_file(), "it stays while it is on the profile");
        let (conn, calls) = steam(willing);
        delete(&conn, fake.0.clone(), ACCOUNT, ids, Some(old.clone()), CLOSED).await.unwrap();
        assert_eq!(CPublishedFileDeleteRequest::decode(&calls.lock().unwrap()[0].1[..]).unwrap().publishedfileid(), 88);
        assert!(!old.path.exists() && !fake.list().contains("old.jpg"));
        // One that was deleted on the website, and one that is only known by its handle.
        assert_eq!(delete_online(&steam(|_| (FILE_NOT_FOUND, Vec::new())).0, Some(1), None).await, Ok(()));
        let (conn, calls) = steam(willing);
        delete_online(&conn, None, Some(77)).await.unwrap();
        assert_eq!(calls.lock().unwrap()[0], ("ClientUCMDeleteScreenshot".into(), [&[1 << 3 | 1][..], &77u64.to_le_bytes()].concat()));
        // The overlay deletes only the picture here, and has to say that a copy stays.
        std::fs::write(disk::list_file(&fake.0, ACCOUNT), LIST).unwrap();
        std::fs::write(&old.path, b"again").unwrap();
        assert_eq!(delete_here(&fake.0, ACCOUNT, &old.path, CLOSED), Ok(true));
        assert!(!old.path.exists() && !fake.list().contains("old.jpg"));
        // One that was never uploaded is nobody's business but this computer's.
        let (conn, calls) = steam(willing);
        let new = fake.shot("new.jpg");
        delete(&conn, fake.0.clone(), ACCOUNT, (None, None), Some(new.clone()), CLOSED).await.unwrap();
        assert!(names(&calls).is_empty() && !new.path.exists());
    }

    #[tokio::test]
    async fn aurora_has_a_folder_of_its_own_without_steam() {
        let fake = Fake::new().await;
        let saved = crate::ingame::save_screenshot_rgb(Path::new(""), 0, 620, 64, 36, vec![9; 64 * 36 * 3]).unwrap();
        let all = shots(Path::new(""), 0, true);
        assert_eq!((all.len(), all[0].game, &all[0].path), (1, 620, &saved));
        assert!(all[0].thumbnail.is_some());
        upload(&steam(willing).0, 0, PathBuf::new(), ME, all[0].clone(), note(Visibility::Unlisted), CLOSED).await.unwrap();
        assert_eq!(shots(Path::new(""), 0, true)[0].note.published, Some(55), "written down in Aurora's file");
        delete_file(Path::new(""), 0, &all[0], CLOSED).unwrap();
        assert!(!saved.exists() && fake.waiting() == 0);
    }

    #[tokio::test]
    async fn reads_what_is_on_the_profile() {
        let details = PublishedFileDetails {
            result: Some(1),
            publishedfileid: Some(9),
            consumer_appid: Some(440),
            short_description: Some("Caption".into()),
            image_url: Some("https://images.example/p.jpg".into()),
            preview_url: Some("javascript:alert(1)".into()),
            hcontent_file: Some(77),
            filename: Some("440/screenshots/20250101120000_1.jpg".into()),
            visibility: Some(2),
            spoiler_tag: Some(true),
            time_created: Some(100),
            reactions: vec![published_file_details::Reaction { reactionid: Some(4), count: Some(2) }],
            ..Default::default()
        };
        let gone = PublishedFileDetails { result: Some(9), ..Default::default() };
        let game = |appid, name: &str| c_published_file_get_user_files_response::App { appid, name: Some(name.into()), ..Default::default() };
        let page = CPublishedFileGetUserFilesResponse { total: Some(51), publishedfiledetails: vec![details, gone], apps: vec![game(Some(440), "Team Fortress 2"), game(None, "Not from Steam")], ..Default::default() }.encode_to_vec();
        let (conn, calls) = steam(move |_| (1, page.clone()));
        let page = online_list(&conn, ME, Some(440), 2).await.unwrap();
        assert_eq!((page.total, page.items.len(), page.games), (51, 1, vec![(440, "Team Fortress 2".to_string())]));
        let one = &page.items[0];
        assert_eq!((one.file.id, one.file.app_id, one.file.description.as_str(), one.handle, one.visibility), (9, 440, "Caption", 77, Visibility::Private));
        assert_eq!((one.file.image.as_deref(), one.file.preview.as_deref(), one.file.spoiler), (Some("https://images.example/p.jpg"), None, true), "only web addresses");
        assert_eq!((one.reactions.as_slice(), &one.shortcut), (&[(4, 2)][..], &None));
        // The same picture on this computer, also when nobody wrote its numbers down.
        let here = |name: &str| Shot { game: 440, name: name.into(), ..Default::default() };
        assert!(one.is(&here("20250101120000_1.jpg")) && !one.is(&here("20250101120000_2.jpg")));
        assert!(one.is(&Shot { note: Note { published: Some(9), ..Default::default() }, ..Default::default() }));
        let asked = CPublishedFileGetUserFilesRequest::decode(&calls.lock().unwrap()[0].1[..]).unwrap();
        assert_eq!((asked.steamid(), asked.appid(), asked.page(), asked.filetype(), asked.privacy()), (ME, 440, 2, 4, 30));
        let answer = Mutex::new(None);
        run(steam(|_| (1, CCloudClientGetAppQuotaUsageResponse { existing_bytes: Some(5), max_num_bytes: Some(100), ..Default::default() }.encode_to_vec())).0, ME, 0, Request::Space, |r| *answer.lock().unwrap() = Some(r)).await;
        assert!(matches!(answer.into_inner().unwrap(), Some(Response::Space { used: 5, total: 100 })));
    }

    /// Field numbers and wire types from Steam's definition.
    #[test]
    fn the_messages_have_steams_format() {
        let add = AddScreenshot { appid: Some(440), rtime32_created: Some(1_704_110_400), spoiler_tag: Some(true), ..Default::default() };
        assert_eq!(add.encode_to_vec(), [&[1 << 3, 0xB8, 0x03, 4 << 3 | 5][..], &1_704_110_400u32.to_le_bytes(), &[12 << 3, 1]].concat());
        let answer = Answer::decode(&[&[1 << 3, 1, 2 << 3 | 1][..], &77u64.to_le_bytes(), &[3 << 3, 99]].concat()[..]).unwrap();
        assert_eq!((answer.eresult(), answer.screenshotid, answer.publishedfileid), (1, Some(77), Some(99)));
        assert_eq!(Answer::decode(&[][..]).unwrap().eresult(), 2);
        assert_eq!(clean_caption(&"я".repeat(500)).chars().count(), CAPTION_MAX);
    }
}
