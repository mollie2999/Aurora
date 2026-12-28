//! Whole runs of an invented game: a signed-in session, a made-up Steam that
//! keeps its cloud, and a shell script that saves into a folder of its own.

use super::*;
use crate::{Command, Event, LaunchArgs, cloud, store};
use model::{CloudConfig, LaunchOption, OwnedApp, SaveRule, SteamId};
use net::{Packet, emsg};
use prost::Message;
use proto::webui;
use sha1::{Digest, Sha1};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;
use tokio::sync::mpsc;

const SAVE: &str = "%GameInstall%saves/slot1.sav";
const SAVE_2: &str = "%GameInstall%saves/slot2.sav";
const STORAGE: &str = "files.invalid";
/// The id of the other computer.
const OTHER: u64 = 7;

/// What the made-up storage serves, by path.
static STORED: LazyLock<Mutex<HashMap<String, Vec<u8>>>> = LazyLock::new(Mutex::default);

/// The body of a file in the made-up storage. It doesn't answer for a file that it doesn't have.
pub(crate) fn stored(url: &reqwest::Url) -> Option<Result<Vec<u8>, String>> {
    (url.host_str() == Some(STORAGE)).then(|| STORED.lock().unwrap().get(url.path()).cloned().ok_or_else(cloud::timed_out))
}

fn sha(data: &[u8]) -> Vec<u8> {
    Sha1::digest(data).to_vec()
}

fn path_of(sha: &[u8]) -> String {
    sha.iter().fold("/".into(), |path, b| format!("{path}{b:02x}"))
}

/// Steam's side: the cloud of one game, and what its calls were.
#[derive(Default)]
struct Steam {
    app: AppId,
    /// Name to checksum.
    files: BTreeMap<String, Vec<u8>>,
    /// Name to the time that the computer gave with it.
    times: BTreeMap<String, u64>,
    change: u64,
    /// The other computer isn't done.
    pending: Option<CCloudPendingRemoteOperation>,
    calls: Vec<String>,
    /// How often it was asked for the size of the cloud.
    sizes: u32,
    /// How long it thinks about each call.
    slow: Duration,
    /// Methods that Steam answers with "busy".
    broken: Vec<&'static str>,
    /// What the other computer sends right after the list of files was read.
    meanwhile: Option<&'static [u8]>,
    /// The game isn't the player's: this member of the family has the only
    /// copy, and plays it.
    lender: Option<SteamId>,
    /// How many files it takes for the game, if there is a limit.
    most: Option<usize>,
    /// Files that it doesn't take, because their bytes are too many.
    too_big: Vec<String>,
}

impl Steam {
    /// The other computer sends a save.
    fn put(&mut self, data: &[u8]) {
        self.put_as(SAVE, data);
    }

    fn put_as(&mut self, name: &str, data: &[u8]) {
        STORED.lock().unwrap().insert(path_of(&sha(data)), data.to_vec());
        self.files.insert(name.into(), sha(data));
        self.change += 1;
    }

    fn put_at(&mut self, name: &str, data: &str, time: u64) {
        self.put_as(name, data.as_bytes());
        self.times.insert(name.into(), time);
    }

    fn family(&self, method: &str, body: &[u8]) -> Option<Vec<u8>> {
        let (id, member_steamid) = (Some(5), Some(self.lender?));
        Some(match method {
            "FamilyGroups.GetFamilyGroupForUser#1" => webui::CFamilyGroupsGetFamilyGroupForUserResponse { family_groupid: id, ..Default::default() }.encode_to_vec(),
            "FamilyGroups.GetFamilyGroup#1" => {
                assert!(webui::CFamilyGroupsGetFamilyGroupRequest::decode(body).unwrap().send_running_apps(), "or Steam doesn't tell who plays");
                webui::CFamilyGroupsGetFamilyGroupResponse::default().encode_to_vec()
            }
            "FamilyGroups.GetSharedLibraryApps#1" => {
                let app = webui::CFamilyGroupsGetSharedLibraryAppsResponseSharedApp { appid: Some(self.app), owner_steamids: vec![self.lender?], ..Default::default() };
                webui::CFamilyGroupsGetSharedLibraryAppsResponse { apps: vec![app], ..Default::default() }.encode_to_vec()
            }
            "FamilyGroupsClient.NotifyRunningApps#1" => {
                let playing_members = vec![webui::CFamilyGroupsClientNotifyRunningAppsNotificationPlayingMember { member_steamid, owner_steamid: member_steamid }];
                let app = webui::CFamilyGroupsClientNotifyRunningAppsNotificationRunningApp { appid: Some(self.app), playing_members };
                webui::CFamilyGroupsClientNotifyRunningAppsNotification { family_groupid: id, running_apps: vec![app] }.encode_to_vec()
            }
            _ => return None,
        })
    }

    fn answer(&mut self, method: &str, body: &[u8]) -> (i32, Vec<u8>) {
        if let Some(body) = self.family(method, body) {
            return (net::eresult::OK, body);
        }
        let name = method.trim_start_matches("Cloud.").trim_end_matches("#1");
        let mut note = |what: String| self.calls.push(what);
        if self.broken.contains(&name) {
            note(format!("{name} failed"));
            return (net::eresult::SERVICE_UNAVAILABLE, Vec::new());
        }
        let ok = |m: Vec<u8>| (net::eresult::OK, m);
        match name {
            "GetAppFileChangelist" => {
                note(name.into());
                let files = self.files.iter().map(|(name, sha)| CCloudAppFileInfo { file_name: Some(name.clone()), sha_file: Some(sha.clone()), raw_file_size: Some(3), time_stamp: self.times.get(name).copied(), ..Default::default() }).collect();
                let list = CCloudGetAppFileChangelistResponse { current_change_number: Some(self.change), files, ..Default::default() };
                if let Some(data) = self.meanwhile.take() {
                    self.put(data);
                }
                ok(list.encode_to_vec())
            }
            "SignalAppLaunchIntent" => {
                let m = CCloudAppLaunchIntentRequest::decode(body).unwrap();
                assert_eq!((m.appid(), m.client_id(), m.device_type()), (self.app, client_id(), 1));
                assert!(!m.machine_name().is_empty());
                note(format!("{name}{}", if m.ignore_pending_operations() { " anyway" } else { "" }));
                let refused = self.pending.is_some() && !m.ignore_pending_operations();
                let answer = CCloudAppLaunchIntentResponse { pending_remote_operations: self.pending.clone().into_iter().collect() };
                (if refused { net::eresult::TOO_MANY_PENDING } else { net::eresult::OK }, answer.encode_to_vec())
            }
            "ClientFileDownload" => {
                let m = CCloudClientFileDownloadRequest::decode(body).unwrap();
                note(name.into());
                let sha = &self.files[m.filename()];
                let answer = CCloudClientFileDownloadResponse {
                    sha_file: Some(sha.clone()),
                    url_host: Some(STORAGE.into()),
                    url_path: Some(path_of(sha)),
                    use_https: Some(true),
                    ..Default::default()
                };
                ok(answer.encode_to_vec())
            }
            "BeginAppUploadBatch" => {
                let m = CCloudBeginAppUploadBatchRequest::decode(body).unwrap();
                assert_eq!(m.client_id(), client_id(), "the computer that told of the start");
                note(name.into());
                ok(CCloudBeginAppUploadBatchResponse { batch_id: Some(1), ..Default::default() }.encode_to_vec())
            }
            // The file itself has nowhere to go: Steam asks for no part of it.
            "ClientBeginFileUpload" => {
                let m = CCloudClientBeginFileUploadRequest::decode(body).unwrap();
                let no_place = self.most.is_some_and(|most| self.files.len() >= most) && !self.files.contains_key(m.filename());
                if no_place || self.too_big.iter().any(|name| name == m.filename()) {
                    note(format!("{name} refused"));
                    return (net::eresult::LIMIT_EXCEEDED, Vec::new());
                }
                self.times.insert(m.filename().into(), m.time_stamp());
                ok(CCloudClientBeginFileUploadResponse::default().encode_to_vec())
            }
            "ClientCommitFileUpload" => {
                let m = CCloudClientCommitFileUploadRequest::decode(body).unwrap();
                if !m.transfer_succeeded() {
                    return ok(CCloudClientCommitFileUploadResponse { file_committed: Some(false) }.encode_to_vec());
                }
                note(name.into());
                self.files.insert(m.filename().into(), m.file_sha().to_vec());
                self.change += 1;
                ok(CCloudClientCommitFileUploadResponse { file_committed: Some(true) }.encode_to_vec())
            }
            "CompleteAppUploadBatchBlocking" => {
                note(name.into());
                ok(Vec::new())
            }
            "SignalAppExitSyncDone" => {
                let m = CCloudAppExitSyncDoneNotification::decode(body).unwrap();
                assert_eq!((m.appid(), m.client_id()), (self.app, client_id()));
                note(format!("{name} required={} completed={}", m.uploads_required(), m.uploads_completed()));
                ok(Vec::new())
            }
            "ClientGetAppQuotaUsage" => {
                self.sizes += 1;
                (net::eresult::FAIL, Vec::new())
            }
            "ClientDeleteFile" => {
                let m = CCloudClientDeleteFileRequest::decode(body).unwrap();
                let copy = m.filename().contains('{') || m.filename().contains("//");
                assert!(m.is_explicit_delete() || copy && m.filename().starts_with('%'), "only the player deletes a save");
                note(format!("{name} {}", m.filename()));
                self.files.remove(m.filename()).expect("a file that is there");
                self.change += 1;
                ok(Vec::new())
            }
            _ => (net::eresult::FAIL, Vec::new()),
        }
    }
}

/// A connection to `steam`. It also names one owned package, so that the
/// session loads its library.
fn connect(steam: &Arc<Mutex<Steam>>) -> (Connection, net::connection::Events) {
    let (conn, mut sent) = Connection::loopback();
    conn.set_session(1, 1);
    let (events_tx, events) = mpsc::unbounded_channel();
    let licenses = CMsgClientLicenseList { eresult: Some(1), licenses: vec![c_msg_client_license_list::License { package_id: Some(1), ..Default::default() }] };
    let licenses = Packet::encode(emsg::CLIENT_LICENSE_LIST, &CMsgProtoBufHeader::default(), &licenses);
    events_tx.send(Packet::decode(&licenses).unwrap().unwrap()).unwrap();
    let (server, steam) = (conn.clone(), steam.clone());
    tokio::spawn(async move {
        while let Some(bytes) = sent.recv().await {
            let p = Packet::decode(&bytes).unwrap().unwrap();
            let (code, body) = match p.header.target_job_name() {
                "" if p.emsg == emsg::CLIENT_PICS_CHANGES_SINCE_REQUEST => (1, CMsgClientPicsChangesSinceResponse { current_change_number: Some(2), ..Default::default() }.encode_to_vec()),
                "" => continue,
                method => {
                    let slow = steam.lock().unwrap().slow;
                    if !slow.is_zero() {
                        tokio::time::sleep(slow).await;
                    }
                    steam.lock().unwrap().answer(method, &p.body)
                }
            };
            if p.header.jobid_source.is_some() {
                let header = CMsgProtoBufHeader { jobid_target: p.header.jobid_source, eresult: Some(code), ..Default::default() };
                let told = (p.header.target_job_name() == "FamilyGroups.GetFamilyGroup#1").then_some("FamilyGroupsClient.NotifyRunningApps#1");
                server.receive(Packet { header, body, ..p });
                if let Some((method, body)) = told.and_then(|m| Some((m, steam.lock().unwrap().family(m, &[])?))) {
                    let header = CMsgProtoBufHeader { target_job_name: Some(method.into()), ..Default::default() };
                    let _ = events_tx.send(Packet { emsg: emsg::SERVICE_METHOD, header, body });
                }
            }
        }
    });
    (conn, events)
}

/// One computer with the game, and its account.
struct Pc {
    me: SteamId,
    app: AppId,
    game: PathBuf,
    steam: Arc<Mutex<Steam>>,
    commands: mpsc::UnboundedSender<Command>,
    events: mpsc::UnboundedReceiver<Event>,
    session: tokio::task::JoinHandle<()>,
}

/// What a start of the game led to.
#[derive(Debug)]
enum Start {
    Runs,
    Asked(Box<CloudReport>, LaunchArgs),
}

impl Pc {
    /// `number` tells the accounts and games of the tests apart.
    async fn new(number: u32, online: bool) -> Pc {
        let me = 76561197960265728 + 900_000 + u64::from(number);
        let id = 4_000_000_000 + number;
        let game = store::config_dir().join(format!("games/{number}"));
        std::fs::create_dir_all(game.join("saves")).unwrap();
        // It runs until the file "end" is there, and leaves with what is in it.
        let script = "#!/bin/sh\ncat saves/slot1.sav > look 2>/dev/null\nmv look found\nwhile [ ! -e end ]; do sleep 0.02; done\nhow=$(cat end)\nrm end\n[ \"$how\" = crash ] && kill -9 $$\nexit 0\n";
        std::fs::write(game.join("game.sh"), script).unwrap();
        std::fs::set_permissions(game.join("game.sh"), std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        let app = OwnedApp {
            app_id: id,
            name: "Invented".into(),
            kind: "game".into(),
            launch: vec![LaunchOption { executable: "game.sh".into(), os_list: "linux".into(), ..Default::default() }],
            cloud: Some(CloudConfig { save_files: vec![SaveRule { root: "GameInstall".into(), path: "saves".into(), pattern: "*.sav".into(), recursive: false }], ..Default::default() }),
            ..Default::default()
        };
        crate::pics::save_library(me, vec![app.clone()]);
        offline::save_account(&offline::AccountCache { steam_id: me, apps: vec![app], ..Default::default() });
        let steam = Arc::new(Mutex::new(Steam { app: id, change: 1, ..Default::default() }));
        let (commands, events, session) = Self::sign_in(me, &steam, online);
        Pc { me, app: id, game, steam, commands, events, session }
    }

    fn sign_in(me: SteamId, steam: &Arc<Mutex<Steam>>, online: bool) -> (mpsc::UnboundedSender<Command>, mpsc::UnboundedReceiver<Event>, tokio::task::JoinHandle<()>) {
        let (commands, inbox) = mpsc::unbounded_channel();
        let (out, events) = mpsc::unbounded_channel();
        let link = online.then(|| connect(steam));
        let session = tokio::spawn(async move {
            let sink: crate::Sink = Arc::new(move |e| _ = out.send(e));
            let _ = crate::session::signed_in(link, inbox, sink, me).await;
        });
        commands.send(Command::CloudSettings { steam_root: Some(store::config_dir().join("steam")), disabled: vec![] }).unwrap();
        (commands, events, session)
    }

    /// Aurora ends, however the game is doing, and starts again.
    async fn restart(&mut self) {
        self.session.abort();
        let _ = (&mut self.session).await;
        (self.commands, self.events, self.session) = Self::sign_in(self.me, &self.steam, true);
    }

    async fn until<T>(&mut self, what: &str, mut found: impl FnMut(Event) -> Option<T>) -> T {
        let wait = async {
            loop {
                let event = self.events.recv().await.expect("the session goes on");
                if let Some(found) = found(event) {
                    return found;
                }
            }
        };
        tokio::time::timeout(Duration::from_secs(20), wait).await.unwrap_or_else(|_| panic!("no {what}"))
    }

    async fn play(&mut self, command: Command) -> Start {
        self.commands.send(command).unwrap();
        self.until("start", |e| match e {
            Event::GameStarted { .. } => Some(Start::Runs),
            Event::CloudReport { report, held_launch: Some(args) } => Some(Start::Asked(Box::new(report), args)),
            Event::Error(e) => panic!("{e}"),
            _ => None,
        })
        .await
    }

    fn launch(&self, args: LaunchArgs) -> Command {
        Command::Launch { app_id: self.app, install_dir: self.game.clone(), args }
    }

    fn save(&self, data: &str) {
        std::fs::write(self.game.join("saves/slot1.sav"), data).unwrap();
    }

    fn saved(&self) -> String {
        std::fs::read_to_string(self.game.join("saves/slot1.sav")).unwrap_or_default()
    }

    /// The second save, which the script leaves alone.
    fn save_2(&self, data: &str) {
        std::fs::write(self.game.join("saves/slot2.sav"), data).unwrap();
    }

    fn saved_2(&self) -> String {
        std::fs::read_to_string(self.game.join("saves/slot2.sav")).unwrap_or_default()
    }

    fn sync(&self, mode: cloud::Mode, keep: Option<Keep>, then_launch: Option<LaunchArgs>) -> Command {
        Command::CloudSync { app_id: self.app, install_dir: self.game.clone(), mode, keep, then_launch }
    }

    /// What was replaced, here or in the cloud.
    fn backups(&self) -> Vec<String> {
        let (mut dirs, mut found) = (vec![cloud::backups_dir(self.app)], Vec::new());
        while let Some(dir) = dirs.pop() {
            for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
                match entry.path() {
                    path if path.is_dir() => dirs.push(path),
                    path => found.push(std::fs::read_to_string(path).unwrap()),
                }
            }
        }
        found.sort();
        found
    }

    /// Sends a command that is refused, and returns why.
    async fn refused(&mut self, command: Command) -> String {
        self.commands.send(command).unwrap();
        self.until("refusal", |e| match e {
            Event::Error(e) => Some(e),
            Event::GameStarted { .. } | Event::CloudReport { .. } => panic!("not refused: {e:?}"),
            _ => None,
        })
        .await
    }

    async fn stopped(&mut self) {
        self.until("end of the game", |e| matches!(e, Event::GameStopped { .. }).then_some(())).await;
    }

    /// The game saves, and ends as it is told to.
    fn end(&self, data: &str, how: &str) {
        self.save(data);
        std::fs::write(self.game.join("end.new"), how).unwrap();
        std::fs::rename(self.game.join("end.new"), self.game.join("end")).unwrap();
    }

    async fn report(&mut self) -> CloudReport {
        self.until("report", |e| if let Event::CloudReport { report, .. } = e { Some(report) } else { None }).await
    }

    /// The game has closed, and its saves are for the next connection.
    async fn waits(&mut self) {
        let app = self.app;
        self.until("list of waiting games", |e| matches!(e, Event::CloudPending(l) if l == [app]).then_some(())).await;
    }

    /// The game in a library folder of its own, and an empty one that it can move to.
    async fn in_a_library(number: u32) -> (Pc, PathBuf, PathBuf) {
        let mut pc = Pc::new(number, true).await;
        let [from, to] = ["one", "two"].map(|name| store::config_dir().join(format!("libraries/{number}/{name}")));
        std::fs::create_dir_all(from.join("steamapps/common")).unwrap();
        std::fs::create_dir_all(&to).unwrap();
        let dir = from.join("steamapps/common/Invented");
        std::fs::rename(&pc.game, &dir).unwrap();
        pc.game = dir;
        let record = format!("\"AppState\"\n{{\n\"appid\" \"{}\"\n\"name\" \"Invented\"\n\"installdir\" \"Invented\"\n\"StateFlags\" \"4\"\n}}\n", pc.app);
        std::fs::write(from.join(format!("steamapps/appmanifest_{}.acf", pc.app)), record).unwrap();
        pc.until("library", |e| matches!(e, Event::Apps(_)).then_some(())).await;
        (pc, from, to)
    }

    fn move_to(&self, library: &Path) -> Command {
        let from = local::library_root_of(&self.game);
        Command::MoveGame { game: local::scan_library(&from).remove(0), dest_library: library.into() }
    }

    /// Ask for a move, and wait for its end.
    async fn moved(&mut self, library: &Path) -> Result<local::manage::MoveReport, String> {
        self.commands.send(self.move_to(library)).unwrap();
        let result = self.until("end of the move", |e| if let Event::MoveFinished { result, .. } = e { Some(result) } else { None }).await;
        if let Ok(report) = &result {
            self.game = report.new_install_dir.clone();
        }
        result
    }

    /// What the game found when it started.
    async fn found(&self) -> String {
        loop {
            match std::fs::read_to_string(self.game.join("found")) {
                Ok(found) => return found,
                Err(_) => tokio::time::sleep(Duration::from_millis(10)).await,
            }
        }
    }

    /// The calls since the last time.
    fn calls(&self) -> Vec<String> {
        std::mem::take(&mut self.steam.lock().unwrap().calls)
    }

    fn cloud_has(&self, data: &str) -> bool {
        self.cloud_has_as(SAVE, data)
    }

    fn cloud_has_as(&self, name: &str, data: &str) -> bool {
        self.steam.lock().unwrap().files.get(name) == Some(&sha(data.as_bytes()))
    }

    fn other(&self, operation: ECloudPendingRemoteOperation) {
        let operation = CCloudPendingRemoteOperation {
            operation: Some(operation.into()),
            machine_name: Some("attic".into()),
            client_id: Some(OTHER),
            time_last_updated: Some(1_700_000_000),
            device_type: Some(544),
            ..Default::default()
        };
        self.steam.lock().unwrap().pending = Some(operation);
    }
}

impl Drop for Pc {
    fn drop(&mut self) {
        self.session.abort();
        // A script that still runs after a failed test.
        let _ = std::fs::write(self.game.join("end"), "");
    }
}

const BEFORE: [&str; 2] = ["GetAppFileChangelist", "SignalAppLaunchIntent"];
/// The list is read twice: before the files here are, and just before they go up.
const UPLOADED: [&str; 6] = [
    "GetAppFileChangelist",
    "GetAppFileChangelist",
    "BeginAppUploadBatch",
    "ClientCommitFileUpload",
    "CompleteAppUploadBatchBlocking",
    "SignalAppExitSyncDone required=true completed=true",
];

#[tokio::test]
async fn a_save_comes_down_before_the_game_and_goes_up_after_it() {
    let mut pc = Pc::new(1, true).await;
    pc.steam.lock().unwrap().put(b"one");
    assert!(matches!(pc.play(pc.launch(Default::default())).await, Start::Runs));
    assert_eq!(pc.calls(), [BEFORE[0], BEFORE[1], "ClientFileDownload"]);
    assert_eq!(pc.steam.lock().unwrap().sizes, 0, "the start doesn't wait for that");
    assert_eq!(pc.found().await, "one");
    assert_eq!(offline::cloud_open(pc.me).len(), 1);
    pc.end("two", "");
    assert_eq!(pc.report().await.uploaded, 1);
    assert_eq!(pc.calls(), UPLOADED);
    assert!(pc.cloud_has("two"));
    assert!(offline::cloud_open(pc.me).is_empty() && offline::cloud_pending(pc.me).is_empty());

    // A run that saves nothing new has nothing to send.
    pc.play(pc.launch(Default::default())).await;
    assert_eq!(pc.calls(), BEFORE);
    pc.end("two", "");
    pc.report().await;
    assert_eq!(pc.calls(), [BEFORE[0], "SignalAppExitSyncDone required=false completed=true"]);
}

#[tokio::test]
async fn a_game_that_crashes_is_settled_like_one_that_ends() {
    let mut pc = Pc::new(2, true).await;
    pc.play(pc.launch(Default::default())).await;
    pc.calls();
    pc.end("one", "crash");
    assert_eq!(pc.report().await.uploaded, 1);
    assert_eq!(pc.calls(), UPLOADED);
    assert!(pc.cloud_has("one"));
}

#[tokio::test]
async fn a_game_that_outlives_aurora_is_settled_at_the_next_start() {
    let mut pc = Pc::new(3, true).await;
    pc.play(pc.launch(Default::default())).await;
    assert_eq!(pc.calls(), BEFORE);
    pc.restart().await;
    // Aurora is back and has its library, but the game still runs.
    pc.until("library", |e| matches!(e, Event::Apps(_)).then_some(())).await;
    pc.save("half");
    tokio::time::sleep(Duration::from_millis(5500)).await;
    assert_eq!(pc.calls(), Vec::<String>::new(), "a save that is being written stays here");
    pc.end("one", "");
    assert_eq!(pc.report().await.uploaded, 1);
    assert_eq!(pc.calls(), UPLOADED);
    assert!(pc.cloud_has("one") && offline::cloud_open(pc.me).is_empty());
}

#[tokio::test]
async fn without_a_connection_the_game_starts_and_steam_hears_of_it_later() {
    let mut pc = Pc::new(4, false).await;
    pc.play(pc.launch(Default::default())).await;
    pc.end("one", "");
    pc.waits().await;
    assert_eq!(pc.calls(), Vec::<String>::new());
    assert!(offline::cloud_open(pc.me).is_empty(), "it waits in the other list now");
    pc.restart().await;
    assert_eq!(pc.report().await.uploaded, 1);
    assert_eq!(pc.calls(), UPLOADED);
    assert!(pc.cloud_has("one") && offline::cloud_pending(pc.me).is_empty());
}

#[tokio::test]
async fn a_game_started_offline_that_outlives_aurora_is_settled_too() {
    let mut pc = Pc::new(14, false).await;
    pc.play(pc.launch(Default::default())).await;
    pc.restart().await;
    pc.end("one", "");
    assert_eq!(pc.report().await.uploaded, 1);
    assert_eq!(pc.calls(), UPLOADED);
}

#[tokio::test]
async fn a_connection_that_is_gone_at_the_end_leaves_the_save_for_the_next_one() {
    let mut pc = Pc::new(5, true).await;
    pc.play(pc.launch(Default::default())).await;
    assert_eq!(pc.calls(), BEFORE);
    pc.commands.send(Command::GoOffline).unwrap();
    pc.until("the loss of the connection", |e| matches!(e, Event::Link(crate::Link::Offline)).then_some(())).await;
    pc.end("one", "");
    pc.waits().await;
    assert_eq!(pc.calls(), Vec::<String>::new());

    // Meanwhile the other computer has sent a save: both are kept.
    pc.steam.lock().unwrap().put(b"theirs");
    pc.restart().await;
    let report = pc.report().await;
    assert_eq!((report.conflicts.len(), report.uploaded, report.downloaded), (1, 0, 0));
    assert_eq!(pc.calls(), [BEFORE[0], "SignalAppExitSyncDone required=true completed=false"]);
    assert!(pc.cloud_has("theirs"));
    assert_eq!(pc.saved(), "one");
    assert_eq!(offline::cloud_pending(pc.me).len(), 1, "it still waits");
}

#[tokio::test]
async fn steam_that_does_not_answer_at_the_end_is_not_told_that_all_is_done() {
    let mut pc = Pc::new(6, true).await;
    pc.play(pc.launch(Default::default())).await;
    pc.calls();
    pc.steam.lock().unwrap().broken = vec!["GetAppFileChangelist"];
    pc.end("one", "");
    assert!(!pc.report().await.errors.is_empty());
    assert_eq!(pc.calls(), ["GetAppFileChangelist failed"]);
    assert_eq!(offline::cloud_pending(pc.me).len(), 1);

    // It answers, but takes no files.
    pc.steam.lock().unwrap().broken = vec!["BeginAppUploadBatch"];
    pc.play(pc.launch(Default::default())).await;
    pc.calls();
    pc.end("two", "");
    pc.report().await;
    assert_eq!(pc.calls(), [BEFORE[0], BEFORE[0], "BeginAppUploadBatch failed", "SignalAppExitSyncDone required=true completed=false"]);
    assert_eq!(offline::cloud_pending(pc.me).len(), 1);
}

#[tokio::test]
async fn the_player_is_asked_when_another_computer_is_not_done() {
    let mut pc = Pc::new(7, true).await;
    pc.steam.lock().unwrap().put(b"old");
    pc.other(ECloudPendingRemoteOperation::KECloudPendingRemoteOperationUploadPending);
    let Start::Asked(report, args) = pc.play(pc.launch(LaunchArgs::user("-novid"))).await else { panic!("it started") };
    let attic = CloudElsewhere { machine: "attic".into(), state: CloudSession::NotUploaded, time: 1_700_000_000, device: 544, here: false };
    assert_eq!(report.elsewhere, [attic]);
    assert_eq!(pc.calls(), BEFORE, "nothing is fetched");
    assert_eq!(pc.saved(), "");
    // "Cancel" sends nothing: Steam never took the start.
    assert!(offline::cloud_open(pc.me).is_empty());

    // "Play anyway" goes through all of it again.
    assert!(matches!(pc.play(pc.launch(LaunchArgs { cloud_anyway: true, ..args })).await, Start::Runs));
    assert_eq!(pc.calls(), [BEFORE[0], "SignalAppLaunchIntent anyway", "ClientFileDownload"]);
    assert_eq!(pc.saved(), "old");

    // The save of the other computer arrives while the game runs.
    pc.steam.lock().unwrap().put(b"theirs");
    pc.end("mine", "");
    let report = pc.report().await;
    assert_eq!((report.conflicts.len(), report.uploaded), (1, 0));
    assert!(pc.cloud_has("theirs"), "it is not written over");
    assert_eq!(pc.saved(), "mine");
}

#[tokio::test]
async fn what_this_computer_left_behind_is_no_reason_to_ask() {
    let mut pc = Pc::new(8, true).await;
    pc.other(ECloudPendingRemoteOperation::KECloudPendingRemoteOperationAppSessionActive);
    pc.steam.lock().unwrap().pending.as_mut().unwrap().client_id = Some(client_id());
    assert!(matches!(pc.play(pc.launch(Default::default())).await, Start::Runs));
    assert_eq!(pc.calls(), [BEFORE[0], BEFORE[1], "SignalAppLaunchIntent anyway"]);
    pc.end("one", "");
    pc.report().await;

    // Steam's own client on this computer has saved into the same folder.
    let here = |pc: &Pc, operation| {
        pc.other(operation);
        let mut steam = pc.steam.lock().unwrap();
        let operation = steam.pending.as_mut().unwrap();
        (operation.machine_name, operation.device_type) = (Some(machine_name()), Some(DEVICE_PC));
    };
    here(&pc, ECloudPendingRemoteOperation::KECloudPendingRemoteOperationUploadPending);
    assert!(matches!(pc.play(pc.launch(Default::default())).await, Start::Runs));
    pc.end("two", "");
    pc.report().await;
    // While it still writes there, the player is told so.
    here(&pc, ECloudPendingRemoteOperation::KECloudPendingRemoteOperationAppSessionActive);
    let Start::Asked(report, _) = pc.play(pc.launch(Default::default())).await else { panic!("it started") };
    assert!(report.elsewhere[0].here);
}

#[tokio::test]
async fn a_start_waits_for_the_saves_of_the_last_run() {
    let mut pc = Pc::new(19, true).await;
    pc.play(pc.launch(Default::default())).await;
    pc.calls();
    pc.steam.lock().unwrap().slow = Duration::from_millis(40);
    let intents = ["SignalAppLaunchIntent", "SignalAppLaunchIntent anyway"];
    let again = [pc.launch(Default::default()), Command::LaunchWithoutCloud { app_id: pc.app, install_dir: pc.game.clone(), args: Default::default() }];
    for ((command, save), intent) in again.into_iter().zip(["one", "two"]).zip(intents) {
        pc.end(save, "");
        // As when Aurora starts a game again through Steam's engine.
        pc.stopped().await;
        assert!(matches!(pc.play(command).await, Start::Runs));
        while !pc.steam.lock().unwrap().calls.iter().any(|c| c == intent) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let calls = pc.calls();
        assert_eq!(calls[..6], UPLOADED, "the last run is settled first");
        assert_eq!(calls.last().unwrap(), intent);
        assert!(pc.cloud_has(save));
        assert_eq!(offline::cloud_open(pc.me).len(), 1, "a crash of Aurora now doesn't lose the new run");
    }
    pc.end("three", "");
}

#[tokio::test]
async fn a_start_can_be_called_off_during_the_sync() {
    let mut pc = Pc::new(20, true).await;
    pc.steam.lock().unwrap().put(b"one");
    pc.steam.lock().unwrap().slow = Duration::from_millis(100);
    pc.commands.send(pc.launch(Default::default())).unwrap();
    pc.until("sync", |e| matches!(e, Event::CloudSyncing { .. }).then_some(())).await;
    while !pc.steam.lock().unwrap().calls.iter().any(|c| c == "SignalAppLaunchIntent") {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    pc.commands.send(Command::StopGame { app_id: pc.app }).unwrap();
    pc.until("end of the start", |e| matches!(e, Event::LaunchCancelled { .. }).then_some(())).await;
    pc.until("end of the sync", |e| match e {
        Event::CloudReport { held_launch, .. } => Some(assert!(held_launch.is_none(), "there is nothing left to ask")),
        Event::GameStarted { .. } => panic!("it started"),
        _ => None,
    })
    .await;
    tokio::time::sleep(Duration::from_millis(150)).await;
    let calls = pc.calls();
    assert_eq!(calls.last().unwrap(), "SignalAppExitSyncDone required=false completed=true");
    assert!(!pc.game.join("found").exists() && offline::cloud_open(pc.me).is_empty());
    // The next press on Play is a new start.
    assert!(matches!(pc.play(pc.launch(Default::default())).await, Start::Runs));
    pc.end("two", "");
}

#[tokio::test]
async fn the_saves_of_a_game_left_running_are_left_alone() {
    let mut pc = Pc::new(21, true).await;
    pc.steam.lock().unwrap().put(b"one");
    pc.play(pc.launch(Default::default())).await;
    pc.restart().await;
    pc.until("library", |e| matches!(e, Event::Apps(_)).then_some(())).await;
    pc.steam.lock().unwrap().put(b"theirs");
    pc.calls();
    let app = pc.app;
    for command in [
        pc.launch(Default::default()),
        Command::LaunchWithoutCloud { app_id: app, install_dir: pc.game.clone(), args: Default::default() },
        pc.sync(cloud::Mode::Sync, None, None),
        Command::CloudDelete { app_id: app, install_dir: pc.game.clone(), names: vec![SAVE.into()] },
    ] {
        let why = pc.refused(command).await;
        assert!(why == "The game is already running" || why.starts_with("Close the game before "), "{why}");
    }
    assert_eq!((pc.calls(), pc.saved()), (vec![], "one".into()));
    // To look is allowed.
    pc.commands.send(pc.sync(cloud::Mode::Check, None, None)).unwrap();
    assert_eq!(pc.report().await.downloaded, 0);
    pc.end("one", "");
}

#[tokio::test]
async fn a_start_that_steam_does_not_note_goes_on() {
    let mut pc = Pc::new(9, true).await;
    pc.steam.lock().unwrap().broken = vec!["SignalAppLaunchIntent"];
    assert!(matches!(pc.play(pc.launch(Default::default())).await, Start::Runs));
}

#[tokio::test]
async fn the_player_is_asked_when_the_saves_cannot_be_looked_at() {
    let mut pc = Pc::new(10, true).await;
    pc.steam.lock().unwrap().broken = vec!["GetAppFileChangelist"];
    let Start::Asked(report, args) = pc.play(pc.launch(Default::default())).await else { panic!("it started") };
    assert!(!report.errors.is_empty() && report.elsewhere.is_empty());
    assert_eq!(pc.calls(), ["GetAppFileChangelist failed"], "Steam isn't told of a start");

    // A save that doesn't arrive.
    pc.steam.lock().unwrap().put(b"one");
    pc.steam.lock().unwrap().broken = vec!["ClientFileDownload"];
    assert!(matches!(pc.play(pc.launch(Default::default())).await, Start::Asked(..)));
    assert_eq!(pc.calls(), [BEFORE[0], BEFORE[1], "ClientFileDownload failed", "SignalAppExitSyncDone required=false completed=true"], "nothing here has to go up");
    assert!(offline::cloud_pending(pc.me).is_empty() && offline::cloud_open(pc.me).is_empty());

    // "Play anyway" leaves the saves alone until the game has closed.
    let play = Command::LaunchWithoutCloud { app_id: pc.app, install_dir: pc.game.clone(), args };
    assert!(matches!(pc.play(play).await, Start::Runs));
    pc.end("mine", "");
    assert_eq!(pc.report().await.conflicts.len(), 1);
    assert_eq!(pc.calls(), ["SignalAppLaunchIntent anyway", BEFORE[0], "SignalAppExitSyncDone required=true completed=false"]);
    assert!(pc.cloud_has("one"));
}

#[tokio::test]
async fn a_conflict_closes_the_session_and_its_answer_opens_it_again() {
    let mut pc = Pc::new(11, true).await;
    pc.save("mine");
    pc.steam.lock().unwrap().put(b"theirs");
    let done = "SignalAppExitSyncDone required=true completed=false";
    let Start::Asked(report, args) = pc.play(pc.launch(Default::default())).await else { panic!("it started") };
    assert_eq!(report.conflicts.len(), 1);
    assert_eq!(pc.calls(), [BEFORE[0], BEFORE[1], done]);

    assert_eq!(offline::cloud_pending(pc.me).len(), 1, "a save that Steam waits for is sent later in any case");

    // While the question is open, the other computer sends yet another save. Aurora sees it when the page of the
    // game looks at the cloud, and when it tries the waiting upload again.
    pc.steam.lock().unwrap().put(b"newer");
    pc.commands.send(pc.sync(cloud::Mode::Check, None, None)).unwrap();
    assert_eq!(pc.report().await.conflicts.len(), 1);
    pc.commands.send(pc.sync(cloud::Mode::Upload, None, None)).unwrap();
    assert_eq!(pc.report().await.conflicts.len(), 1);
    let keep = |pc: &Pc, change, args| pc.sync(cloud::Mode::Sync, Some(Keep::Here(change)), Some(args));
    let Start::Asked(again, args) = pc.play(keep(&pc, report.change, args)).await else { panic!("a save went that nobody was asked about") };
    assert!(pc.cloud_has("newer") && pc.backups().is_empty());
    pc.calls();
    assert!(matches!(pc.play(keep(&pc, again.change, args)).await, Start::Runs));
    let saved = [&BEFORE[..], &["ClientFileDownload"], &UPLOADED[1..5]].concat();
    assert_eq!(pc.calls(), saved, "the session stays open while the game runs");
    assert!(pc.cloud_has("mine") && offline::cloud_pending(pc.me).is_empty());
    assert_eq!(pc.backups(), ["newer"], "what the cloud had is kept here");
}

#[tokio::test]
async fn the_saves_of_two_computers_do_not_mix() {
    let mut pc = Pc::new(15, true).await;
    pc.steam.lock().unwrap().put(b"1 old");
    pc.steam.lock().unwrap().put_as(SAVE_2, b"2 old");
    pc.play(pc.launch(Default::default())).await;
    // While it runs, the other computer changes both. Only one of them has a conflict.
    pc.steam.lock().unwrap().put(b"1 there");
    pc.steam.lock().unwrap().put_as(SAVE_2, b"2 there");
    pc.save_2("2 here");
    pc.end("1 old", "");
    let report = pc.report().await;
    assert_eq!((report.conflicts.len(), report.waiting), (1, 1));

    // Nothing moves until the player has answered.
    let Start::Asked(report, args) = pc.play(pc.launch(Default::default())).await else { panic!("it started") };
    assert_eq!((report.conflicts.len(), report.downloaded), (1, 0));
    assert_eq!((pc.saved(), pc.saved_2()), ("1 old".into(), "2 here".into()));
    pc.play(pc.sync(cloud::Mode::Sync, Some(Keep::Here(report.change)), Some(args))).await;
    assert_eq!((pc.saved(), pc.saved_2()), ("1 old".into(), "2 here".into()));
    assert!(pc.cloud_has("1 old") && pc.cloud_has_as(SAVE_2, "2 here"));
    assert_eq!(pc.backups(), ["1 there", "2 there"]);

    // The same the other way round: a save without a conflict doesn't go up beside one that has one.
    pc.steam.lock().unwrap().put_as(SAVE_2, b"2 newer");
    pc.save_2("2 mine");
    pc.end("1 mine", "");
    let report = pc.report().await;
    assert_eq!((report.conflicts.len(), report.uploaded, report.waiting), (1, 0, 2));
    assert!(pc.cloud_has("1 old"));
    let Start::Asked(_, args) = pc.play(pc.launch(Default::default())).await else { panic!("it started") };
    pc.play(pc.sync(cloud::Mode::Sync, Some(Keep::Cloud), Some(args))).await;
    assert_eq!((pc.saved(), pc.saved_2()), ("1 old".into(), "2 newer".into()));
    assert_eq!(pc.backups(), ["1 mine", "1 there", "2 mine", "2 there"]);
}

#[tokio::test]
async fn what_the_cloud_gives_up_has_to_be_kept_first() {
    let mut pc = Pc::new(16, true).await;
    pc.save("mine");
    pc.steam.lock().unwrap().put(b"theirs");
    let Start::Asked(report, args) = pc.play(pc.launch(Default::default())).await else { panic!("it started") };
    pc.steam.lock().unwrap().broken = vec!["ClientFileDownload"];
    let Start::Asked(report, _) = pc.play(pc.sync(cloud::Mode::Sync, Some(Keep::Here(report.change)), Some(args))).await else { panic!("it started") };
    assert_eq!((report.errors.len(), report.uploaded, report.waiting), (1, 0, 1));
    assert!(pc.cloud_has("theirs"));
}

#[tokio::test]
async fn progress_after_a_deletion_in_the_cloud_goes_up() {
    let mut pc = Pc::new(17, true).await;
    pc.play(pc.launch(Default::default())).await;
    pc.end("one", "");
    pc.report().await;
    pc.steam.lock().unwrap().files.clear();
    // A run without progress leaves the cloud empty.
    for (save, goes_up) in [("one", false), ("two", true)] {
        pc.play(pc.launch(Default::default())).await;
        pc.end(save, "");
        assert_eq!(pc.report().await.uploaded == 1, goes_up);
        assert_eq!(pc.cloud_has(save), goes_up);
    }
}

#[tokio::test]
async fn storage_that_does_not_answer_is_asked_once() {
    let mut pc = Pc::new(18, true).await;
    for name in [SAVE, SAVE_2] {
        pc.steam.lock().unwrap().files.insert(name.into(), sha(b"in no storage"));
    }
    let Start::Asked(report, _) = pc.play(pc.launch(Default::default())).await else { panic!("it started") };
    assert_eq!(report.errors.len(), 1);
    assert_eq!(pc.calls().iter().filter(|c| *c == "ClientFileDownload").count(), 1);
}

#[tokio::test]
async fn a_save_that_arrives_during_the_sync_is_not_written_over() {
    let mut pc = Pc::new(12, true).await;
    pc.play(pc.launch(Default::default())).await;
    pc.calls();
    pc.steam.lock().unwrap().meanwhile = Some(b"theirs");
    pc.end("mine", "");
    let report = pc.report().await;
    assert_eq!((report.uploaded, report.errors.len()), (0, 1));
    assert_eq!(pc.calls(), [BEFORE[0], BEFORE[0], "SignalAppExitSyncDone required=true completed=false"]);
    assert!(pc.cloud_has("theirs"));
}

#[tokio::test]
async fn a_game_that_does_not_start_is_settled() {
    let mut pc = Pc::new(13, true).await;
    std::fs::remove_file(pc.game.join("game.sh")).unwrap();
    pc.commands.send(pc.launch(Default::default())).unwrap();
    pc.until("error", |e| matches!(e, Event::Error(_)).then_some(())).await;
    pc.report().await;
    assert_eq!(pc.calls(), [BEFORE[0], BEFORE[1], BEFORE[0], "SignalAppExitSyncDone required=false completed=true"]);
    assert!(offline::cloud_open(pc.me).is_empty());
}

#[tokio::test]
async fn the_official_client_takes_over_without_a_session_of_ours() {
    let steam = Arc::new(Mutex::new(Steam { app: 5, ..Default::default() }));
    let (conn, _events) = connect(&steam);
    hand_over(&conn, 5);
    while steam.lock().unwrap().calls.is_empty() {
        tokio::task::yield_now().await;
    }
    assert_eq!(steam.lock().unwrap().calls, ["SignalAppExitSyncDone required=false completed=true"]);
}

const RUNS: &str = "Close the game before moving it.";

#[tokio::test]
async fn a_game_that_runs_is_not_moved() {
    let (mut pc, _, to) = Pc::in_a_library(30).await;
    pc.play(pc.launch(Default::default())).await;
    assert_eq!(pc.moved(&to).await.unwrap_err(), RUNS);
    // Aurora ends and starts again. The game doesn't.
    pc.restart().await;
    pc.until("library", |e| matches!(e, Event::Apps(_)).then_some(())).await;
    assert_eq!(pc.moved(&to).await.unwrap_err(), RUNS);
    pc.end("one", "");
    pc.report().await;

    // Somebody else started it, as Steam's own client does.
    let mut game = std::process::Command::new(pc.game.join("game.sh")).current_dir(&pc.game).spawn().unwrap();
    assert_eq!(pc.moved(&to).await.unwrap_err(), RUNS);
    pc.end("two", "");
    game.wait().unwrap();
    pc.moved(&to).await.unwrap();
    assert_eq!((pc.saved(), pc.game.starts_with(&to)), ("two".into(), true));
}

#[tokio::test]
async fn only_a_sync_that_sends_saves_says_so() {
    let mut pc = Pc::new(40, true).await;
    pc.steam.lock().unwrap().put(b"one");
    pc.until("library", |e| matches!(e, Event::Apps(_)).then_some(())).await;
    let mut state = crate::State::default();
    // The page of a game looks, a download and a start fetch.
    let commands = [pc.sync(cloud::Mode::Check, None, None), pc.sync(cloud::Mode::Download, None, None), pc.sync(cloud::Mode::Sync, None, None), pc.launch(Default::default())];
    for (command, sends) in commands.into_iter().zip([false, false, true, false]) {
        pc.commands.send(command).unwrap();
        state.apply(&pc.until("sync", |e| matches!(e, Event::CloudSyncing { .. }).then_some(e)).await);
        assert_eq!((state.cloud_syncing.contains(&pc.app), state.cloud_sending.contains(&pc.app)), (true, sends));
        state.apply(&pc.until("report", |e| matches!(e, Event::CloudReport { .. }).then_some(e)).await);
        assert!(state.cloud_syncing.is_empty() && state.cloud_sending.is_empty());
    }
    pc.until("start", |e| matches!(e, Event::GameStarted { .. }).then_some(())).await;
    pc.end("two", "");
    let sync = pc.until("upload", |e| if let Event::CloudSyncing { sends, .. } = e { Some(sends) } else { None }).await;
    assert!(sync, "the saves of a game that has closed go up");
}

#[tokio::test]
async fn a_move_and_steam_cloud_keep_out_of_each_others_way() {
    let (mut pc, _, to) = Pc::in_a_library(31).await;
    pc.steam.lock().unwrap().put(b"level 9");
    pc.steam.lock().unwrap().slow = Duration::from_millis(200);
    // A save is on its way down.
    pc.commands.send(pc.sync(cloud::Mode::Sync, None, None)).unwrap();
    assert_eq!(pc.moved(&to).await.unwrap_err(), "Steam Cloud is already syncing this game.");
    assert_eq!((pc.report().await.downloaded, pc.saved()), (1, "level 9".into()));
    // Play was pressed, and the start waits for the cloud.
    pc.commands.send(pc.launch(Default::default())).unwrap();
    pc.until("sync", |e| matches!(e, Event::CloudSyncing { .. }).then_some(())).await;
    assert_eq!(pc.moved(&to).await.unwrap_err(), RUNS);
    pc.until("start", |e| matches!(e, Event::GameStarted { .. }).then_some(())).await;
    pc.end("level 10", "");
    // The save goes up after the game.
    pc.stopped().await;
    assert_eq!(pc.moved(&to).await.unwrap_err(), "Steam Cloud is already syncing this game.");
    assert_eq!(pc.report().await.uploaded, 1);
    assert!(pc.cloud_has("level 10"));

    // The other way round.
    pc.calls();
    let delete = Command::CloudDelete { app_id: pc.app, install_dir: pc.game.clone(), names: vec![SAVE.into()] };
    for command in [pc.move_to(&to), pc.sync(cloud::Mode::Sync, None, None), pc.sync(cloud::Mode::Sync, None, Some(Default::default())), delete, pc.sync(cloud::Mode::Check, None, None)] {
        pc.commands.send(command).unwrap();
    }
    let mut refused = Vec::new();
    let game = pc.until("end of the move", |e| match e {
        Event::MoveFinished { result, .. } => Some(result.unwrap().new_install_dir),
        Event::Error(why) => {
            refused.push(why);
            None
        }
        Event::CloudReport { .. } | Event::GameStarted { .. } => panic!("not refused: {e:?}"),
        _ => None,
    })
    .await;
    pc.game = game;
    assert_eq!(refused, ["Another file operation is already in progress for this game."; 3]);
    assert_eq!((pc.calls(), pc.saved()), (vec![], "level 10".into()));
}

#[tokio::test]
async fn a_save_that_waits_goes_up_from_the_new_folder() {
    let (mut pc, _, to) = Pc::in_a_library(32).await;
    pc.save("old");
    pc.commands.send(pc.sync(cloud::Mode::Upload, None, None)).unwrap();
    assert_eq!(pc.report().await.uploaded, 1);
    // As after a run without a connection.
    pc.save("new");
    offline::add_cloud_pending(pc.me, pc.app, &pc.game);
    offline::add_cloud_open(pc.me, pc.app, &pc.game);
    pc.moved(&to).await.unwrap();
    let there = vec![(pc.app, pc.game.clone())];
    assert_eq!((offline::cloud_pending(pc.me), offline::cloud_open(pc.me)), (there.clone(), there));
    offline::remove_cloud_open(pc.me, pc.app);
    pc.restart().await;
    assert_eq!(pc.report().await.uploaded, 1);
    assert!(pc.cloud_has("new") && offline::cloud_pending(pc.me).is_empty());
}

#[tokio::test]
async fn an_old_prefix_in_the_new_library_is_no_progress() {
    let (mut pc, from, to) = Pc::in_a_library(33).await;
    for library in [&from, &to] {
        let prefix = library.join(format!("steamapps/compatdata/{}/pfx", pc.app));
        std::fs::create_dir_all(prefix).unwrap();
    }
    pc.save("level 50");
    pc.commands.send(pc.sync(cloud::Mode::Upload, None, None)).unwrap();
    assert_eq!(pc.report().await.uploaded, 1);
    assert!(pc.moved(&to).await.unwrap().prefix_stayed);
    // Shorter than a prefix with the saves in it: what the game finds now is older.
    pc.save("level 1");
    for mode in [cloud::Mode::Download, cloud::Mode::Upload] {
        pc.commands.send(pc.sync(mode, None, None)).unwrap();
        let report = pc.report().await;
        assert_eq!((report.conflicts.len(), report.uploaded, report.downloaded), (1, 0, 0));
    }
    assert!(pc.cloud_has("level 50") && pc.saved() == "level 1");
}

#[tokio::test]
async fn a_shared_game_without_a_free_copy_asks_before_it_starts() {
    let mut pc = Pc::new(50, true).await;
    let lender = pc.me + 1;
    pc.steam.lock().unwrap().lender = Some(lender);
    pc.until("library", |e| matches!(e, Event::Apps(_)).then_some(())).await;
    pc.commands.send(Command::LoadFamily { language: "english".into() }).unwrap();
    pc.until("family", |e| matches!(e, Event::Family { result: Ok(_), .. }).then_some(())).await;
    // What Steam told is on its way.
    tokio::time::sleep(Duration::from_millis(100)).await;
    pc.commands.send(pc.launch(LaunchArgs::user("-novid"))).unwrap();
    let (args, playing) = pc
        .until("question", |e| match e {
            Event::SharedCopyInUse { args, playing, .. } => Some((args, playing)),
            Event::GameLaunching { .. } | Event::GameStarted { .. } | Event::Error(_) => panic!("not asked: {e:?}"),
            _ => None,
        })
        .await;
    assert_eq!((playing, args.user.as_str()), (vec![lender], "-novid"));
    // "Start anyway".
    let anyway = pc.launch(LaunchArgs { copies_anyway: true, ..args });
    assert!(matches!(pc.play(anyway).await, Start::Runs));
    pc.end("level 1", "");
    pc.stopped().await;
}

#[test]
fn this_computer_keeps_its_id() {
    let id = client_id();
    assert_ne!(id, 0);
    let kept = std::fs::read_to_string(store::config_dir().join("cloud/client-id")).unwrap();
    assert_eq!(kept.parse(), Ok(id));
}

/// A game whose saves are in a folder named after the account, with room for
/// `most` files in the cloud. Returns the folder and the names of the two saves,
/// each as Steam has it and as Aurora up to 1.0.0-rc8 sent it.
fn with_a_folder_per_account(pc: &Pc, most: u32) -> (cloud::Target, PathBuf, [String; 2], [String; 2]) {
    let rule = SaveRule { root: "GameInstall".into(), path: "saves/{64BitSteamID}".into(), pattern: "*.sav".into(), recursive: false };
    let config = CloudConfig { max_files: most, save_files: vec![rule], ..Default::default() };
    let t = cloud::Target { app_id: pc.app, steam_id: pc.me, install_dir: pc.game.clone(), steam_root: None, config: Some(config), cell_id: 0, prefix_user: None };
    let dir = pc.game.join(format!("saves/{}", pc.me));
    std::fs::create_dir_all(&dir).unwrap();
    let names = |of: &str| ["a", "b"].map(|n| format!("%GameInstall%saves/{of}/{n}.sav"));
    pc.steam.lock().unwrap().most = Some(most as usize);
    (t, dir, names(&pc.me.to_string()), names("{64BitSteamID}"))
}

/// Write a file with this time. Its bytes can be fetched once Steam has it.
fn write_at(path: &Path, data: &str, time: u64) {
    std::fs::write(path, data).unwrap();
    std::fs::File::options().write(true).open(path).unwrap().set_modified(std::time::UNIX_EPOCH + Duration::from_secs(time)).unwrap();
    STORED.lock().unwrap().insert(path_of(&sha(data.as_bytes())), data.into());
}

/// The record of the last sync, with these names and bytes.
fn record(t: &cloud::Target, files: &[(&str, &str)]) {
    let files: BTreeMap<&str, String> = files.iter().map(|(name, data)| (*name, path_of(&sha(data.as_bytes()))[1..].into())).collect();
    let path = store::config_dir().join(format!("cloud/{}/{}.json", t.steam_id & 0xFFFF_FFFF, t.app_id));
    store::write_private(&path, serde_json::json!({ "files": files }).to_string().as_bytes()).unwrap();
}

async fn start(conn: &Connection, t: &cloud::Target) -> (CloudReport, bool) {
    before(conn, t, Mode::Download, None, false, &AtomicBool::new(false)).await
}

fn text(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_default()
}

#[tokio::test]
async fn a_second_copy_makes_room_for_a_new_save() {
    let pc = Pc::new(39, false).await;
    let (t, dir, [a, b], [double, _]) = with_a_folder_per_account(&pc, 2);
    write_at(&dir.join("a.sav"), "one", 1);
    write_at(&dir.join("b.sav"), "two", 2);
    for name in [&a, &double] {
        pc.steam.lock().unwrap().put_as(name, b"one");
    }
    let (conn, _events) = connect(&pc.steam);
    let look = after(&conn, &t, Mode::Check, None).await;
    assert_eq!((look.cloud_files, look.max_files, look.files.len(), look.waiting), (2, 2, 1, 1), "one line for each save");
    assert!(look.conflicts.is_empty() && look.left_out.is_empty(), "there will be room: {look:?}");
    assert!(pc.cloud_has_as(&double, "one"), "a look changes nothing");
    pc.calls();

    let report = after(&conn, &t, Mode::Upload, None).await;
    assert!(settled(&report) && report.left_out.is_empty(), "{report:?}");
    assert_eq!((report.uploaded, report.waiting, report.cloud_files), (1, 0, 2));
    assert!(pc.cloud_has_as(&a, "one") && pc.cloud_has_as(&b, "two") && !pc.cloud_has_as(&double, "one"));
    let delete = format!("ClientDeleteFile {double}");
    assert_eq!(pc.calls()[..7], [UPLOADED[0], UPLOADED[1], UPLOADED[2], &delete, UPLOADED[3], UPLOADED[4], UPLOADED[5]]);
    assert_eq!(pc.backups(), Vec::<String>::new(), "the same bytes are still there");
}

#[tokio::test]
async fn an_older_second_copy_never_comes_down_over_the_save() {
    let pc = Pc::new(41, false).await;
    let (t, dir, [a, _], [double, _]) = with_a_folder_per_account(&pc, 20);
    write_at(&dir.join("a.sav"), "new", 50);
    // The clock of the computer that sent it was ahead.
    pc.steam.lock().unwrap().put_at(&double, "old", 100);
    pc.steam.lock().unwrap().put_at(&a, "new", 50);
    let (conn, _events) = connect(&pc.steam);
    // The answer to a question that would have fetched the old one. No start waits until the copy is gone.
    let (report, go) = before(&conn, &t, Mode::Sync, Some(Keep::Cloud), false, &AtomicBool::new(false)).await;
    assert!(go && report.downloaded == 0 && pc.cloud_has_as(&double, "old"), "{report:?}");
    let report = after(&conn, &t, Mode::Sync, None).await;
    assert!(settled(&report) && report.downloaded == 0 && report.cloud_files == 1, "{report:?}");
    assert_eq!(text(&dir.join("a.sav")), "new");
    assert!(pc.cloud_has_as(&a, "new") && !pc.cloud_has_as(&double, "old"));
    assert_eq!(pc.backups(), ["old"]);
}

#[tokio::test]
async fn a_save_that_only_has_the_wrong_name_gets_the_right_one_first() {
    let pc = Pc::new(42, false).await;
    let (t, dir, [a, _], [double, _]) = with_a_folder_per_account(&pc, 20);
    pc.steam.lock().unwrap().put_as(&double, b"one");
    let (conn, _events) = connect(&pc.steam);
    let report = after(&conn, &t, Mode::Sync, None).await;
    assert_eq!((report.downloaded, report.uploaded, report.waiting, settled(&report)), (1, 0, 0, true), "{report:?}");
    assert_eq!(text(&dir.join("a.sav")), "one");
    assert!(pc.cloud_has_as(&a, "one") && pc.cloud_has_as(&double, "one"), "both until the new one is there");
    after(&conn, &t, Mode::Sync, None).await;
    assert!(pc.cloud_has_as(&a, "one") && !pc.cloud_has_as(&double, "one"));
    // From now on there is nothing to put right.
    pc.calls();
    after(&conn, &t, Mode::Sync, None).await;
    assert_eq!(pc.calls(), [UPLOADED[0], "SignalAppExitSyncDone required=false completed=true"]);
}

#[tokio::test]
async fn a_clock_that_is_ahead_brings_no_old_save_back() {
    let pc = Pc::new(44, false).await;
    let (t, dir, [a, _], [double, _]) = with_a_folder_per_account(&pc, 20);
    pc.steam.lock().unwrap().put_at(&double, "level 1", 1000);
    let (conn, _events) = connect(&pc.steam);
    assert!(start(&conn, &t).await.1);
    write_at(&dir.join("a.sav"), "level 2", 900);
    // The old name goes with the batch that brings the new one.
    assert_eq!(after(&conn, &t, Mode::Upload, None).await.uploaded, 1);
    assert_eq!(pc.steam.lock().unwrap().files.keys().collect::<Vec<_>>(), [&a]);
    let (report, go) = start(&conn, &t).await;
    assert_eq!((go, report.downloaded, text(&dir.join("a.sav"))), (true, 0, "level 2".into()));
}

#[tokio::test]
async fn the_saves_that_the_player_kept_stay_and_the_others_are_backed_up() {
    for (number, proper) in [(45, None), (46, Some("steam"))] {
        let pc = Pc::new(number, false).await;
        let (t, dir, [a, _], [double, _]) = with_a_folder_per_account(&pc, 20);
        write_at(&dir.join("a.sav"), "mine", 50);
        if let Some(data) = proper {
            pc.steam.lock().unwrap().put_at(&a, data, 90);
        }
        pc.steam.lock().unwrap().put_at(&double, "theirs", 100);
        let (conn, _events) = connect(&pc.steam);
        let (asked, go) = start(&conn, &t).await;
        assert_eq!((asked.conflicts.len(), go), (1, false));
        assert_eq!(after(&conn, &t, Mode::Sync, Some(Keep::Here(asked.change))).await.uploaded, 1);
        let (report, go) = start(&conn, &t).await;
        assert_eq!((go, report.downloaded, text(&dir.join("a.sav"))), (true, 0, "mine".into()));
        assert!(pc.cloud_has_as(&a, "mine") && !pc.cloud_has_as(&double, "theirs"));
        assert_eq!(pc.backups(), proper.into_iter().chain(["theirs"]).collect::<Vec<_>>());
    }
}

#[tokio::test]
async fn the_time_does_not_choose_between_two_names() {
    // Another computer has sent a save with an earlier time under the proper name, or nothing has changed.
    for (number, there, downloaded) in [(47, "theirs", 1), (48, "old", 0)] {
        let pc = Pc::new(number, false).await;
        let (t, dir, [a, _], [double, _]) = with_a_folder_per_account(&pc, 20);
        write_at(&dir.join("a.sav"), "old", 50);
        record(&t, &[(&a, "old")]);
        pc.steam.lock().unwrap().put_at(&a, there, 40);
        pc.steam.lock().unwrap().put_at(&double, "before", 100);
        let (conn, _events) = connect(&pc.steam);
        let (report, go) = start(&conn, &t).await;
        assert_eq!((go, report.downloaded, report.conflicts.len()), (true, downloaded, 0));
        after(&conn, &t, Mode::Upload, None).await;
        assert_eq!(text(&dir.join("a.sav")), there);
        assert!(pc.cloud_has_as(&a, there));
    }
}

#[tokio::test]
async fn a_changed_save_takes_the_place_of_its_copy_in_a_full_cloud() {
    let pc = Pc::new(49, false).await;
    let (t, dir, [a, b], doubles) = with_a_folder_per_account(&pc, 2);
    for (name, double) in ["a", "b"].into_iter().zip(&doubles) {
        write_at(&dir.join(format!("{name}.sav")), "one", 50);
        pc.steam.lock().unwrap().put_at(double, "one", 50);
    }
    let (conn, _events) = connect(&pc.steam);
    assert!(start(&conn, &t).await.1);
    // Later than the changed one, but it is new and there is no place.
    write_at(&dir.join("c.sav"), "new", 90);
    for data in ["two", "three"] {
        write_at(&dir.join("a.sav"), data, 60);
        let report = after(&conn, &t, Mode::Upload, None).await;
        assert_eq!((report.uploaded, report.waiting, report.left_out.len()), (1, 0, 1), "{report:?}");
        assert!(pc.cloud_has_as(&a, data));
    }
    let files = pc.steam.lock().unwrap().files.keys().cloned().collect::<Vec<_>>();
    assert_eq!(files, [a, doubles[1].clone()], "one that didn't change keeps its place and its name");
    write_at(&dir.join("b.sav"), "two", 70);
    after(&conn, &t, Mode::Upload, None).await;
    assert!(pc.cloud_has_as(&b, "two") && !pc.cloud_has_as(&doubles[1], "one"));
}

#[tokio::test]
async fn a_save_that_grew_too_big_is_known_to_the_other_computers() {
    let pc = Pc::new(51, false).await;
    let (t, dir, [a, _], _) = with_a_folder_per_account(&pc, 20);
    write_at(&dir.join("a.sav"), "more", 60);
    record(&t, &[(&a, "one")]);
    pc.steam.lock().unwrap().put_at(&a, "one", 50);
    pc.steam.lock().unwrap().too_big = vec![a.clone()];
    let (conn, _events) = connect(&pc.steam);
    let report = after(&conn, &t, Mode::Upload, None).await;
    assert_eq!((report.waiting, &report.left_out, settled(&report)), (1, &vec![a], true), "no error, and no try every hour");
    assert_eq!(pc.calls().last().unwrap(), "SignalAppExitSyncDone required=true completed=false");
}

#[tokio::test]
async fn a_save_that_found_no_room_goes_up_once_a_file_was_deleted() {
    let mut pc = Pc::new(52, true).await;
    pc.until("library", |e| matches!(e, Event::Apps(_)).then_some(())).await;
    pc.steam.lock().unwrap().put_as(SAVE_2, b"2");
    pc.steam.lock().unwrap().most = Some(1);
    pc.save_2("2");
    pc.play(pc.launch(Default::default())).await;
    // It changes too, but the player deletes it: it isn't sent again.
    pc.save_2("2 more");
    pc.steam.lock().unwrap().too_big = vec![SAVE_2.into()];
    pc.end("new", "");
    assert_eq!(pc.report().await.left_out, [SAVE, SAVE_2]);
    pc.steam.lock().unwrap().too_big.clear();
    let delete = Command::CloudDelete { app_id: pc.app, install_dir: pc.game.clone(), names: vec![SAVE_2.into()] };
    pc.commands.send(delete).unwrap();
    let report = pc.report().await;
    assert_eq!((report.uploaded, report.waiting, report.left_out.len(), report.errors.len()), (1, 0, 0, 0));
    assert!(pc.cloud_has("new") && !pc.steam.lock().unwrap().files.contains_key(SAVE_2));
    assert_eq!(pc.saved_2(), "2 more");
}

#[tokio::test]
async fn a_deleted_save_does_not_come_back_from_its_second_copy() {
    let pc = Pc::new(53, false).await;
    let (t, dir, [a, _], [double, _]) = with_a_folder_per_account(&pc, 20);
    write_at(&dir.join("a.sav"), "one", 50);
    for name in [&a, &double] {
        pc.steam.lock().unwrap().put_at(name, "one", 50);
    }
    let (conn, _events) = connect(&pc.steam);
    assert_eq!(cloud::delete(&conn, &t, &[a.clone()]).await.unwrap(), [a, double]);
    assert_eq!(after(&conn, &t, Mode::Sync, None).await.waiting, 0);
    assert!(pc.steam.lock().unwrap().files.is_empty());
}

#[tokio::test]
async fn names_that_differ_in_their_slashes_have_a_backup_each() {
    let pc = Pc::new(54, false).await;
    let (t, dir, [a, _], [double, _]) = with_a_folder_per_account(&pc, 20);
    write_at(&dir.join("a.sav"), "mine", 70);
    pc.steam.lock().unwrap().put_at(&a, "theirs", 100);
    for (name, data) in [(&a, "1"), (&double, "2")] {
        pc.steam.lock().unwrap().put_at(&name.replace("/a.sav", "//a.sav"), data, 10);
    }
    pc.steam.lock().unwrap().put_at(&double, "3", 10);
    let (conn, _events) = connect(&pc.steam);
    // Steam doesn't let go of them at first. One backup of each is enough.
    pc.steam.lock().unwrap().broken = vec!["ClientDeleteFile"];
    let report = after(&conn, &t, Mode::Sync, Some(Keep::Cloud)).await;
    assert_eq!((report.downloaded, settled(&report), report.cloud_files), (1, true, 4), "{report:?}");
    after(&conn, &t, Mode::Sync, None).await;
    assert_eq!(pc.steam.lock().unwrap().files.len(), 4);
    assert_eq!(pc.backups(), ["1", "2", "3", "mine"]);
    pc.steam.lock().unwrap().broken.clear();
    after(&conn, &t, Mode::Sync, None).await;
    assert_eq!(pc.steam.lock().unwrap().files.len(), 1);
    assert_eq!(pc.backups(), ["1", "2", "3", "mine"]);
}

#[tokio::test]
async fn nobody_waits_for_second_copies() {
    let pc = Pc::new(55, false).await;
    let (t, dir, _, _) = with_a_folder_per_account(&pc, 20);
    let name = |of: &str, n: &str| format!("%GameInstall%saves/{of}/{n}.sav");
    let me = pc.me.to_string();
    for n in ["1", "2", "3"] {
        write_at(&dir.join(format!("{n}.sav")), n, 50);
        pc.steam.lock().unwrap().put_at(&name(&me, n), n, 50);
        // The storage doesn't answer for them.
        pc.steam.lock().unwrap().files.insert(name("{64BitSteamID}", n), sha(b"in no storage"));
    }
    write_at(&dir.join("new.sav"), "new", 60);
    let (conn, _events) = connect(&pc.steam);
    let report = after(&conn, &t, Mode::Upload, None).await;
    assert!(settled(&report) && report.uploaded == 1, "{report:?}");
    let mut expected = UPLOADED.to_vec();
    expected.extend([UPLOADED[0], "ClientFileDownload"]);
    assert_eq!(pc.calls(), expected, "the new save goes first, and a silent storage is asked once");
    assert_eq!(pc.steam.lock().unwrap().files.len(), 7, "without a backup they stay");

    // Steam is busy when only copies would go: that is no error of the sync.
    pc.steam.lock().unwrap().broken = vec!["BeginAppUploadBatch"];
    for n in ["1", "2", "3"] {
        pc.steam.lock().unwrap().put_as(&name("{64BitSteamID}", n), n.as_bytes());
    }
    let report = after(&conn, &t, Mode::Upload, None).await;
    assert!(settled(&report) && report.cloud_files == 7, "{report:?}");
}

#[tokio::test]
async fn the_record_of_an_older_aurora_counts() {
    // Only this PC has changed the save, or only the other one.
    for (number, here, there) in [(56, "two", "one"), (57, "one", "two")] {
        let pc = Pc::new(number, false).await;
        let (t, dir, _, [double, _]) = with_a_folder_per_account(&pc, 20);
        write_at(&dir.join("a.sav"), here, 60);
        record(&t, &[(&double, "one")]);
        pc.steam.lock().unwrap().put_at(&double, there, 50);
        let (conn, _events) = connect(&pc.steam);
        let report = after(&conn, &t, Mode::Sync, None).await;
        assert_eq!((report.conflicts.len(), report.uploaded + report.downloaded), (0, 1), "{report:?}");
        assert_eq!(text(&dir.join("a.sav")), "two");
    }
    // It is about the second copy when the cloud has another save under the proper name.
    let pc = Pc::new(58, false).await;
    let (t, dir, [a, _], [double, _]) = with_a_folder_per_account(&pc, 20);
    write_at(&dir.join("a.sav"), "one", 60);
    record(&t, &[(&double, "one")]);
    pc.steam.lock().unwrap().put_at(&double, "one", 50);
    pc.steam.lock().unwrap().put_at(&a, "theirs", 50);
    let (conn, _events) = connect(&pc.steam);
    assert_eq!(start(&conn, &t).await.0.conflicts.len(), 1);
}

#[tokio::test]
async fn a_name_that_the_game_gave_stays() {
    let pc = Pc::new(59, false).await;
    let (mut t, ..) = with_a_folder_per_account(&pc, 20);
    t.steam_root = Some(pc.game.join("steam"));
    let remote = pc.game.join(format!("steam/userdata/{}/{}/remote/dir", pc.me & 0xFFFF_FFFF, pc.app));
    std::fs::create_dir_all(&remote).unwrap();
    write_at(&remote.join("x"), "one", 50);
    pc.steam.lock().unwrap().put_at("dir//x", "one", 50);
    let (conn, _events) = connect(&pc.steam);
    for _ in 0..2 {
        after(&conn, &t, Mode::Upload, None).await;
    }
    assert_eq!(pc.steam.lock().unwrap().files.keys().collect::<Vec<_>>(), ["dir//x"]);
}

#[tokio::test]
async fn a_folder_with_the_placeholder_as_its_name_is_no_save() {
    let pc = Pc::new(60, false).await;
    let (mut t, dir, [a, _], [double, _]) = with_a_folder_per_account(&pc, 20);
    t.config.as_mut().unwrap().save_files.push(SaveRule { root: "GameInstall".into(), path: "saves".into(), pattern: "*".into(), recursive: true });
    // Steam's own client has fetched the second copy.
    let literal = pc.game.join("saves/{64BitSteamID}");
    std::fs::create_dir_all(&literal).unwrap();
    write_at(&literal.join("a.sav"), "old", 10);
    write_at(&dir.join("a.sav"), "new", 50);
    pc.steam.lock().unwrap().put_at(&a, "new", 50);
    pc.steam.lock().unwrap().put_at(&double, "old", 10);
    let (conn, _events) = connect(&pc.steam);
    for _ in 0..3 {
        assert_eq!(after(&conn, &t, Mode::Upload, None).await.uploaded, 0);
        assert_eq!(pc.steam.lock().unwrap().files.keys().collect::<Vec<_>>(), [&a]);
    }
}

#[tokio::test]
async fn as_many_new_saves_go_up_as_there_are_places() {
    // Places (0: no limit known), saves in the cloud, second copies, new saves, how many of these stay here.
    let cases = [(3, 3, 0, 1, 1), (3, 2, 0, 1, 0), (3, 2, 0, 2, 1), (2, 3, 0, 1, 1), (3, 2, 1, 2, 1), (4, 2, 2, 2, 0), (2, 3, 2, 1, 1), (0, 3, 1, 3, 0)];
    for (number, (most, there, copies, new, stay)) in (61..).zip(cases) {
        let pc = Pc::new(number, false).await;
        let (t, dir, _, _) = with_a_folder_per_account(&pc, most);
        pc.steam.lock().unwrap().most = Some(most as usize).filter(|most| *most > 0);
        for n in 0..there {
            write_at(&dir.join(format!("{n}.sav")), &n.to_string(), 50);
            let of = [pc.me.to_string(), "{64BitSteamID}".into()];
            for of in &of[..if n < copies { 2 } else { 1 }] {
                pc.steam.lock().unwrap().put_at(&format!("%GameInstall%saves/{of}/{n}.sav"), &n.to_string(), 50);
            }
        }
        for n in 0..new {
            write_at(&dir.join(format!("new{n}.sav")), "new", 60 + n);
        }
        let (conn, _events) = connect(&pc.steam);
        let report = after(&conn, &t, Mode::Upload, None).await;
        let case = format!("{most} {there} {copies} {new}: {report:?}");
        assert_eq!((report.left_out.len(), u64::from(report.uploaded), report.waiting, settled(&report)), (stay, new - stay as u64, 0, true), "{case}");
        assert_eq!(pc.steam.lock().unwrap().files.len() as u64, there + new - stay as u64, "{case}");
        assert_eq!(report.cloud_files as usize, pc.steam.lock().unwrap().files.len(), "{case}");
        // The ones saved last go first.
        assert!((0..stay).all(|n| report.left_out.iter().any(|name| name.ends_with(&format!("new{n}.sav")))), "{case}");
    }
}

#[tokio::test]
async fn a_save_that_steam_refused_goes_up_after_the_second_copies_went() {
    let pc = Pc::new(70, false).await;
    let (mut t, dir, [a, b], [double, _]) = with_a_folder_per_account(&pc, 2);
    // The library doesn't know the limit.
    t.config.as_mut().unwrap().max_files = 0;
    write_at(&dir.join("a.sav"), "one", 50);
    write_at(&dir.join("b.sav"), "two", 60);
    for name in [&a, &double] {
        pc.steam.lock().unwrap().put_at(name, "one", 50);
    }
    let (conn, _events) = connect(&pc.steam);
    let report = after(&conn, &t, Mode::Upload, None).await;
    assert_eq!((report.uploaded, report.left_out.len(), report.waiting), (1, 0, 0), "{report:?}");
    assert_eq!(pc.steam.lock().unwrap().files.keys().collect::<Vec<_>>(), [&a, &b]);
    assert_eq!(pc.calls().last().unwrap(), UPLOADED[5]);
}

#[tokio::test]
async fn a_full_cloud_is_no_error_and_is_not_asked_again_and_again() {
    let pc = Pc::new(43, false).await;
    let (t, dir, [a, b], _) = with_a_folder_per_account(&pc, 1);
    pc.steam.lock().unwrap().put_as(&a, b"one");
    std::fs::write(dir.join("a.sav"), "one").unwrap();
    std::fs::write(dir.join("b.sav"), "two").unwrap();
    let (conn, _events) = connect(&pc.steam);
    pc.calls();
    let report = after(&conn, &t, Mode::Upload, None).await;
    assert!(settled(&report), "{report:?}");
    assert_eq!((&report.left_out, report.waiting), (&vec![b.clone()], 0));
    assert_eq!(pc.calls(), [UPLOADED[0], "SignalAppExitSyncDone required=false completed=true"], "no batch for nothing");
    assert_eq!(after(&conn, &t, Mode::Check, None).await.left_out, [b.clone()], "a look says it too");

    // The library doesn't know the limit, or the bytes are used up: Steam refuses the file, and the other one still goes up.
    let t = cloud::Target { config: t.config.map(|c| CloudConfig { max_files: 0, ..c }), ..t };
    std::fs::write(dir.join("a.sav"), "more").unwrap();
    let report = after(&conn, &t, Mode::Upload, None).await;
    assert!(settled(&report) && report.left_out == [b], "{report:?}");
    assert_eq!((report.uploaded, report.waiting), (1, 0));
    assert!(pc.cloud_has_as(&a, "more"));
}
